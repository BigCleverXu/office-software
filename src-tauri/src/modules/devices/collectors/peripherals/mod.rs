//! 外接外设采集：仅保留外接设备，过滤内置、总线与虚拟设备。

use super::Section;
use crate::modules::devices::model::PeripheralInfo;

/// 一轮外设扫描结果。
#[derive(Debug, Clone, Default)]
pub struct PeripheralScan {
    pub devices: Vec<PeripheralInfo>,
    pub hidden_device_count: i64,
}

#[cfg(any(target_os = "macos", test))]
impl PeripheralScan {
    /// 合并多个数据源的结果，并按稳定标识去重；重复时保留信息更完整的一条。
    pub fn merge(scans: Vec<PeripheralScan>) -> PeripheralScan {
        let mut merged = PeripheralScan::default();
        let mut positions: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();

        for scan in scans {
            merged.hidden_device_count += scan.hidden_device_count;
            for device in scan.devices {
                let key = dedupe_key(&device);
                match positions.get(&key) {
                    Some(&position) => {
                        if completeness(&device) > completeness(&merged.devices[position]) {
                            merged.devices[position] = device;
                        }
                    }
                    None => {
                        positions.insert(key, merged.devices.len());
                        merged.devices.push(device);
                    }
                }
            }
        }

        merged
    }
}

#[cfg(any(target_os = "macos", test))]
fn dedupe_key(device: &PeripheralInfo) -> String {
    if let Some(serial) = device.serial.as_deref().filter(|serial| !serial.is_empty()) {
        return format!("serial:{serial}");
    }
    if !device.id.is_empty() && device.id != device.name {
        return format!("id:{}", device.id);
    }
    format!(
        "name:{}|{}",
        device.name.to_lowercase(),
        device.connection.kind
    )
}

#[cfg(any(target_os = "macos", test))]
fn completeness(device: &PeripheralInfo) -> i32 {
    let mut score = 0;
    if device.vendor.is_some() {
        score += 1;
    }
    if device.model.is_some() {
        score += 1;
    }
    if device.serial.is_some() {
        score += 1;
    }
    if let Some(battery) = &device.battery {
        score += 1;
        if battery.percent.is_some() {
            score += 2;
        }
    }
    score
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
// 蓝牙地址归一化与去重是跨平台纯函数，Windows 映射在非 Windows 平台的测试中也会使用。
#[cfg(any(target_os = "macos", target_os = "windows", test))]
mod bluetooth;
// PnP 记录映射与过滤是纯函数，测试时在非 Windows 平台也会编译，便于 fixture 驱动单测。
#[cfg(any(target_os = "windows", test))]
mod windows_mapping;
// Logitech HID++ 2.0：使用 hidapi，协议解析与扫描均为跨平台实现。
mod hidpp;
// Razer 2.4G 电量：协议纯函数跨平台可测，HID 采集仅在 Windows 编译。
mod razer;

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn collect_platform() -> Section<PeripheralScan> {
    #[cfg(target_os = "macos")]
    {
        macos::collect()
    }
    #[cfg(target_os = "windows")]
    {
        windows::collect()
    }
}

/// 合并平台扫描与 HID++ 扫描。
///
/// HID++ 是增强数据源：不可用时只附加告警，不把整段外设标记为失败。
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn collect() -> Section<PeripheralScan> {
    let platform = collect_platform();
    let mut warnings = platform.warnings;
    let platform_present = platform.data.is_some();
    let platform_failed = platform.failed;
    let mut scan = platform.data.unwrap_or_default();

    let hidpp = hidpp::collect();
    let hidpp_found = hidpp
        .data
        .as_ref()
        .is_some_and(|scan| !scan.devices.is_empty());
    if let Some(hidpp_scan) = hidpp.data {
        hidpp::merge_into(&mut scan, hidpp_scan.devices);
    }
    warnings.extend(hidpp.warnings);

    Section {
        data: (platform_present || hidpp_found).then_some(scan),
        failed: platform_failed,
        warnings,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn collect() -> Section<PeripheralScan> {
    Section::unavailable("当前平台不提供外设信息")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::devices::model::{BatteryInfo, ConnectionInfo};

    fn device(id: &str, name: &str, serial: Option<&str>) -> PeripheralInfo {
        PeripheralInfo {
            id: id.to_string(),
            name: name.to_string(),
            kind: "other".to_string(),
            connection: ConnectionInfo {
                kind: "usb".to_string(),
                evidence: "system".to_string(),
                confidence: "high".to_string(),
            },
            serial: serial.map(str::to_string),
            connected: true,
            ..PeripheralInfo::default()
        }
    }

    #[test]
    fn merge_deduplicates_by_serial_and_keeps_richer_entry() {
        let mut rich = device("old", "MX Master 3", Some("SN-1"));
        rich.vendor = Some("Logitech".to_string());
        rich.battery = Some(BatteryInfo {
            percent: Some(85.0),
            ..BatteryInfo::default()
        });

        let merged = PeripheralScan::merge(vec![
            PeripheralScan {
                devices: vec![device("id-1", "MX Master 3", Some("SN-1"))],
                hidden_device_count: 1,
            },
            PeripheralScan {
                devices: vec![rich],
                hidden_device_count: 2,
            },
        ]);

        assert_eq!(merged.devices.len(), 1);
        assert_eq!(merged.devices[0].vendor.as_deref(), Some("Logitech"));
        assert_eq!(
            merged.devices[0]
                .battery
                .as_ref()
                .and_then(|battery| battery.percent),
            Some(85.0)
        );
        assert_eq!(merged.hidden_device_count, 3);
    }

    #[test]
    fn merge_keeps_devices_with_different_connections() {
        let mut bluetooth = device("", "MX Keys", None);
        bluetooth.connection.kind = "bluetooth".to_string();
        let usb = device("", "MX Keys", None);

        let merged = PeripheralScan::merge(vec![PeripheralScan {
            devices: vec![bluetooth, usb],
            hidden_device_count: 0,
        }]);

        assert_eq!(merged.devices.len(), 2);
    }
}
