//! 外设电量缓存。
//!
//! 设备休眠或本轮读取失败时，用最后已知电量回填并标记 `stale`；`updatedAt` 保留
//! 真实读取时间，避免把旧值伪装成本轮实时值。缓存超过 24 小时后丢弃。

use std::collections::HashMap;

use super::model::{BatteryInfo, PeripheralInfo};

/// 电量缓存的保留时长：超过 24 小时的读数不再回填。
pub const BATTERY_CACHE_TTL_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone)]
struct CachedBattery {
    battery: BatteryInfo,
    cached_at: i64,
}

/// 按稳定键缓存每个外设的最后一次电量读数。
#[derive(Debug, Default)]
pub struct BatteryCache {
    entries: HashMap<String, CachedBattery>,
}

impl BatteryCache {
    /// 缓存键：优先外设稳定 id，其次名称（不区分大小写）。
    fn key(device: &PeripheralInfo) -> Option<String> {
        let id = device.id.trim();
        if !id.is_empty() {
            return Some(format!("id:{id}"));
        }
        let name = device.name.trim().to_lowercase();
        (!name.is_empty()).then(|| format!("name:{name}"))
    }

    /// 应用缓存：
    /// - 本轮读到电量：更新缓存，`stale = false`；
    /// - 本轮没有电量但缓存有效：回填缓存值，`stale = true`，保留原 `updatedAt`；
    /// - 缓存过期或不存在：保持 `None`。
    pub fn apply(&mut self, devices: &mut [PeripheralInfo], now: i64) {
        self.entries
            .retain(|_, entry| now.saturating_sub(entry.cached_at) <= BATTERY_CACHE_TTL_MS);

        for device in devices.iter_mut() {
            let Some(key) = Self::key(device) else {
                continue;
            };

            match device.battery.as_mut() {
                Some(battery) if !battery.stale => {
                    if battery.updated_at.is_none() {
                        battery.updated_at = Some(now);
                    }
                    self.entries.insert(
                        key,
                        CachedBattery {
                            battery: battery.clone(),
                            cached_at: now,
                        },
                    );
                }
                _ => {
                    if let Some(entry) = self.entries.get(&key) {
                        let mut battery = entry.battery.clone();
                        battery.stale = true;
                        device.battery = Some(battery);
                    }
                }
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::devices::model::ConnectionInfo;

    fn device(id: &str, name: &str) -> PeripheralInfo {
        PeripheralInfo {
            id: id.to_string(),
            name: name.to_string(),
            kind: "mouse".to_string(),
            connection: ConnectionInfo::default(),
            connected: true,
            ..PeripheralInfo::default()
        }
    }

    fn battery(percent: f64, updated_at: i64) -> BatteryInfo {
        BatteryInfo {
            percent: Some(percent),
            charging: false,
            source: "hidpp".to_string(),
            updated_at: Some(updated_at),
            stale: false,
        }
    }

    #[test]
    fn fresh_reading_updates_cache_without_stale_flag() {
        let mut cache = BatteryCache::default();
        let mut devices = vec![device("id-1", "MX Master 3")];
        devices[0].battery = Some(battery(80.0, 1_000));

        cache.apply(&mut devices, 2_000);

        let stored = devices[0].battery.as_ref().expect("battery");
        assert_eq!(stored.percent, Some(80.0));
        assert!(!stored.stale);
        assert_eq!(stored.updated_at, Some(1_000));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn missing_reading_backfills_last_known_value_as_stale() {
        let mut cache = BatteryCache::default();
        let mut fresh = vec![device("id-1", "MX Master 3")];
        fresh[0].battery = Some(battery(80.0, 1_000));
        cache.apply(&mut fresh, 2_000);

        let mut later = vec![device("id-1", "MX Master 3")];
        cache.apply(&mut later, 3_000);

        let stored = later[0].battery.as_ref().expect("backfilled battery");
        assert_eq!(stored.percent, Some(80.0));
        assert!(stored.stale);
        // 保留真实读取时间，而不是本轮时间。
        assert_eq!(stored.updated_at, Some(1_000));
    }

    #[test]
    fn expired_cache_is_dropped() {
        let mut cache = BatteryCache::default();
        let mut fresh = vec![device("id-1", "MX Master 3")];
        fresh[0].battery = Some(battery(80.0, 1_000));
        cache.apply(&mut fresh, 2_000);

        let mut later = vec![device("id-1", "MX Master 3")];
        cache.apply(&mut later, 2_000 + BATTERY_CACHE_TTL_MS + 1);

        assert!(later[0].battery.is_none());
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn cache_without_any_reading_keeps_battery_none() {
        let mut cache = BatteryCache::default();
        let mut devices = vec![device("id-1", "MX Master 3")];
        cache.apply(&mut devices, 1_000);
        assert!(devices[0].battery.is_none());
    }

    #[test]
    fn falls_back_to_name_when_id_is_empty() {
        let mut cache = BatteryCache::default();
        let mut fresh = vec![device("", "MX Keys")];
        fresh[0].battery = Some(battery(55.0, 1_000));
        cache.apply(&mut fresh, 2_000);

        let mut later = vec![device("", "mx keys")];
        cache.apply(&mut later, 3_000);

        let stored = later[0].battery.as_ref().expect("backfilled battery");
        assert_eq!(stored.percent, Some(55.0));
        assert!(stored.stale);
    }
}
