//! 「同桌」持久化：画质预设与已配对设备。
//!
//! 复用 `settings` 表的键值存储（不新增表），整体以 JSON 保存。
//! 安全约束：token 只保存 SHA-256 十六进制摘要，明文只在签发时返回一次。

use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::db::Db;

/// `settings` 表中的键名。
const STORE_KEY: &str = "deskmate";
/// 已配对设备上限。
pub const MAX_PAIRED_DEVICES: usize = 8;
/// 默认画质。
pub const DEFAULT_QUALITY: &str = "auto";
/// 画质白名单。
const QUALITIES: [&str; 4] = ["auto", "high", "balanced", "saver"];

/// 已配对设备记录：`token_hash` 为 token 的 SHA-256 十六进制。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDeviceRecord {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
}

/// 持久化的偏好设置。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMatePrefs {
    pub quality: String,
    pub devices: Vec<PairedDeviceRecord>,
}

impl Default for DeskMatePrefs {
    fn default() -> Self {
        Self {
            quality: DEFAULT_QUALITY.to_string(),
            devices: Vec::new(),
        }
    }
}

/// 画质白名单校验：非法值回退为自动。
pub fn normalize_quality(quality: &str) -> String {
    let value = quality.trim();
    if QUALITIES.contains(&value) {
        value.to_string()
    } else {
        DEFAULT_QUALITY.to_string()
    }
}

/// token → SHA-256 十六进制（数据库只存该摘要）。
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// 已配对设备与画质预设的读写入口。
#[derive(Clone)]
pub struct DeskMateStore {
    db: Arc<Db>,
}

impl DeskMateStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    /// 读取偏好设置；缺失或 JSON 损坏时回退默认值。
    pub fn load(&self) -> DeskMatePrefs {
        let Some(raw) = self.db.read_setting(STORE_KEY) else {
            return DeskMatePrefs::default();
        };
        match serde_json::from_str::<DeskMatePrefs>(&raw) {
            Ok(prefs) => DeskMatePrefs {
                quality: normalize_quality(&prefs.quality),
                devices: prefs
                    .devices
                    .into_iter()
                    .filter(|device| !device.token_hash.trim().is_empty())
                    .collect(),
            },
            Err(error) => {
                eprintln!("[deskmate] 读取配置失败，已回退默认值：{error}");
                DeskMatePrefs::default()
            }
        }
    }

    pub fn save(&self, prefs: &DeskMatePrefs) {
        let json = match serde_json::to_string(prefs) {
            Ok(json) => json,
            Err(error) => {
                eprintln!("[deskmate] 序列化配置失败：{error}");
                return;
            }
        };
        if let Err(error) = self.db.write_setting(STORE_KEY, &json) {
            eprintln!("[deskmate] 保存配置失败：{error}");
        }
    }

    /// 更新画质预设并落盘。
    pub fn set_quality(&self, quality: &str) -> DeskMatePrefs {
        let mut prefs = self.load();
        prefs.quality = normalize_quality(quality);
        self.save(&prefs);
        prefs
    }

    /// 新增已配对设备；超过上限返回中文错误，重复 id 覆盖旧记录。
    pub fn add_device(&self, record: PairedDeviceRecord) -> Result<DeskMatePrefs, String> {
        let mut prefs = self.load();
        prefs.devices.retain(|device| device.id != record.id);
        if prefs.devices.len() >= MAX_PAIRED_DEVICES {
            return Err("已配对设备已达上限，请先在电脑端移除旧设备".to_string());
        }
        prefs.devices.push(record);
        self.save(&prefs);
        Ok(prefs)
    }

    /// 移除已配对设备。
    pub fn remove_device(&self, id: &str) -> DeskMatePrefs {
        let mut prefs = self.load();
        prefs.devices.retain(|device| device.id != id);
        self.save(&prefs);
        prefs
    }

    /// 按 token 摘要查找设备。
    pub fn find_by_token_hash(&self, hash: &str) -> Option<PairedDeviceRecord> {
        let hash = hash.trim();
        if hash.is_empty() {
            return None;
        }
        self.load()
            .devices
            .into_iter()
            .find(|device| device.token_hash == hash)
    }

    /// 记录设备最近一次在线时间。
    pub fn touch_device(&self, id: &str, now: i64) {
        let mut prefs = self.load();
        let mut touched = false;
        for device in prefs.devices.iter_mut().filter(|device| device.id == id) {
            device.last_seen_at = Some(now);
            touched = true;
        }
        if touched {
            self.save(&prefs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> DeskMateStore {
        let db = Arc::new(Db::open_in_memory().expect("内存数据库应可用"));
        DeskMateStore::new(db)
    }

    fn record(id: &str, hash: &str) -> PairedDeviceRecord {
        PairedDeviceRecord {
            id: id.to_string(),
            name: "iPad · Safari".to_string(),
            token_hash: hash.to_string(),
            created_at: 1_000,
            last_seen_at: None,
        }
    }

    #[test]
    fn defaults_when_missing() {
        let store = store();
        let prefs = store.load();
        assert_eq!(prefs.quality, "auto");
        assert!(prefs.devices.is_empty());
    }

    #[test]
    fn corrupt_json_falls_back_to_defaults() {
        let store = store();
        store
            .db
            .write_setting(STORE_KEY, "{not json")
            .expect("写入应成功");
        let prefs = store.load();
        assert_eq!(prefs.quality, "auto");
        assert!(prefs.devices.is_empty());
        // 非法画质同样回退为自动。
        store
            .db
            .write_setting(STORE_KEY, r#"{"quality":"ultra","devices":[]}"#)
            .expect("写入应成功");
        assert_eq!(store.load().quality, "auto");
    }

    #[test]
    fn add_device_respects_limit() {
        let store = store();
        for index in 0..MAX_PAIRED_DEVICES {
            let hash = hash_token(&format!("token-{index}"));
            store
                .add_device(record(&format!("d{index}"), &hash))
                .expect("未达上限应成功");
        }
        let error = store
            .add_device(record("overflow", &hash_token("token-overflow")))
            .expect_err("超过上限应失败");
        assert_eq!(error, "已配对设备已达上限，请先在电脑端移除旧设备");
        assert_eq!(store.load().devices.len(), MAX_PAIRED_DEVICES);
    }

    #[test]
    fn find_by_token_hash_and_touch() {
        let store = store();
        let hash = hash_token("secret-token");
        store.add_device(record("d1", &hash)).expect("新增应成功");
        assert_eq!(store.load().devices[0].last_seen_at, None);

        let found = store.find_by_token_hash(&hash).expect("应能按摘要找到");
        assert_eq!(found.id, "d1");
        assert!(store.find_by_token_hash("deadbeef").is_none());
        assert!(store.find_by_token_hash("").is_none());

        store.touch_device("d1", 2_000);
        assert_eq!(store.load().devices[0].last_seen_at, Some(2_000));
        // 不存在的设备不应写入。
        store.touch_device("missing", 3_000);
        assert_eq!(store.load().devices[0].last_seen_at, Some(2_000));
    }

    #[test]
    fn remove_device_drops_record() {
        let store = store();
        let hash = hash_token("token-a");
        store.add_device(record("a", &hash)).expect("新增应成功");
        store
            .add_device(record("b", &hash_token("token-b")))
            .expect("新增应成功");
        let prefs = store.remove_device("a");
        assert_eq!(prefs.devices.len(), 1);
        assert_eq!(prefs.devices[0].id, "b");
        assert!(store.find_by_token_hash(&hash).is_none());
    }

    #[test]
    fn set_quality_persists_and_normalizes() {
        let store = store();
        assert_eq!(store.set_quality("saver").quality, "saver");
        assert_eq!(store.load().quality, "saver");
        assert_eq!(store.set_quality("bogus").quality, "auto");
    }

    #[test]
    fn hash_token_is_sha256_hex() {
        let hash = hash_token("abc");
        assert_eq!(hash.len(), 64);
        assert!(hash.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_eq!(
            hash,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
