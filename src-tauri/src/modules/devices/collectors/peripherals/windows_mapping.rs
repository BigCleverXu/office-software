//! Windows PnP 设备记录到外设模型的纯映射、过滤与电量解析。
//!
//! 该模块不依赖 Windows API：SetupAPI / PowerShell 采集结果都会先转成
//! [`PnPDeviceRecord`]，再交给这里统一过滤、分类、去重，因此可以在 macOS 上用
//! JSON fixture 做单元测试。

use serde_json::{Map, Value};

use super::bluetooth;
use super::PeripheralScan;
use crate::models::now_ms;
use crate::modules::devices::model::{BatteryInfo, ConnectionInfo, PeripheralInfo};

/// 允许出现在外设清单中的 PnP 设备类（小写比较）。
pub const ALLOWED_CLASSES: [&str; 12] = [
    "mouse",
    "keyboard",
    "hidclass",
    "usb",
    "usbdevice",
    "bluetooth",
    "audioendpoint",
    "monitor",
    "display",
    "media",
    "image",
    "printer",
];

/// 系统内部/虚拟设备的总线前缀，直接排除。
const EXCLUDED_PREFIXES: [&str; 2] = ["root\\", "swd\\"];

/// 名称中包含这些关键字的视为集线器或虚拟设备。
const EXCLUDED_NAME_KEYWORDS: [&str; 5] =
    ["root hub", "generic usb hub", "virtual", "集线器", "虚拟"];

/// 传感器类不属于外接外设。
const EXCLUDED_CLASSES: [&str; 3] = ["sensor", "sensors", "sensorcollection"];

/// 单个 PnP 设备的采集结果（SetupAPI 与 PowerShell 共用）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PnPDeviceRecord {
    pub friendly_name: Option<String>,
    pub class: Option<String>,
    pub manufacturer: Option<String>,
    pub instance_id: String,
    pub connected: Option<bool>,
    pub classic_battery: Option<f64>,
    pub class_of_device: Option<u32>,
}

/// BLE 扫描到的电量。
#[derive(Debug, Clone, PartialEq)]
pub struct BleBattery {
    pub name: String,
    pub percent: f64,
}

/// 过滤结果：保留、排除（计入 hidden），或与设备清单无关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordDecision {
    Include,
    Exclude,
    Ignore,
}

/// 解析 `Get-PnpDevice ... | ConvertTo-Json -Compress` 的输出。
///
/// PowerShell 在只有一个结果时输出对象，多个结果时输出数组；空结果输出空文本。
pub fn parse_powershell_json(text: &str) -> Vec<PnPDeviceRecord> {
    let text = text.trim().trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    collect_powershell_records(&value, &mut records);
    records
}

fn collect_powershell_records(value: &Value, records: &mut Vec<PnPDeviceRecord>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_powershell_records(item, records);
            }
        }
        Value::Object(map) => {
            let instance_id = map
                .get("InstanceId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            records.push(PnPDeviceRecord {
                friendly_name: powershell_text(map, "FriendlyName"),
                class: powershell_text(map, "Class"),
                manufacturer: None,
                instance_id,
                connected: None,
                classic_battery: None,
                class_of_device: None,
            });
        }
        _ => {}
    }
}

fn powershell_text(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// 判断一条记录应该保留、排除还是忽略。
pub fn decide(record: &PnPDeviceRecord) -> RecordDecision {
    let instance = record.instance_id.trim().to_lowercase();
    if instance.is_empty() {
        return RecordDecision::Ignore;
    }

    let class = record.class.as_deref().unwrap_or("").trim().to_lowercase();
    let name = record
        .friendly_name
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_lowercase();

    // 主板/软件设备总线上的节点都是系统内部设备。
    if EXCLUDED_PREFIXES
        .iter()
        .any(|prefix| instance.starts_with(prefix))
    {
        return RecordDecision::Exclude;
    }
    if EXCLUDED_CLASSES.contains(&class.as_str()) {
        return RecordDecision::Exclude;
    }
    if EXCLUDED_NAME_KEYWORDS
        .iter()
        .any(|keyword| name.contains(keyword))
    {
        return RecordDecision::Exclude;
    }
    if name.is_empty() {
        return RecordDecision::Ignore;
    }
    if ALLOWED_CLASSES.contains(&class.as_str()) {
        return RecordDecision::Include;
    }
    // USB / 蓝牙总线上但不属于白名单类的设备（打印机固件、调试口等）不计入清单。
    if instance.starts_with("usb\\")
        || instance.starts_with("usbstor\\")
        || instance.starts_with("bthenum\\")
        || instance.starts_with("bthle\\")
    {
        return RecordDecision::Exclude;
    }
    RecordDecision::Ignore
}

/// 把 PnP 记录转换成外设清单，并统计被排除的设备数量。
pub fn build_scan(records: &[PnPDeviceRecord]) -> PeripheralScan {
    let mut scan = PeripheralScan::default();
    let mut positions: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    // 蓝牙 HID 子节点常拿不到地址，用名称索引兜底，避免与父节点生成两张卡片。
    let mut bluetooth_by_name: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();

    // 同一蓝牙地址的电量可能只出现在被过滤的节点上（例如 Class 为 System 的 HFP 节点），
    // 先按地址汇总，稍后补给缺少电量的设备。同地址取第一个有效值。
    let mut bluetooth_batteries: std::collections::HashMap<String, f64> =
        std::collections::HashMap::new();
    for record in records {
        let Some(percent) = record.classic_battery else {
            continue;
        };
        let Some(address) = bluetooth::address_from_instance_id(&record.instance_id) else {
            continue;
        };
        bluetooth_batteries.entry(address).or_insert(percent);
    }

    for record in records {
        match decide(record) {
            RecordDecision::Exclude => {
                scan.hidden_device_count += 1;
                continue;
            }
            RecordDecision::Ignore => continue,
            RecordDecision::Include => {}
        }

        let Some(name) = record
            .friendly_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };

        let connection = connection_of(record);
        let is_bluetooth = connection.kind == "bluetooth";
        let instance_id = record.instance_id.trim();
        // 蓝牙音频设备的 PnP 名称常带 AVRCP / Stereo 等服务后缀，展示与归并统一使用
        // 归一化名称，避免 `xxx Avrcp 传输` 这类长名称压过真实名称。
        let display_name = if is_bluetooth {
            bluetooth::normalize_bluetooth_name(name)
        } else {
            name.to_string()
        };
        // 蓝牙设备优先使用地址作为稳定 id；父节点 BTHENUM 与同地址子节点因此可合并。
        let id = if is_bluetooth {
            bluetooth::address_from_instance_id(instance_id)
                .unwrap_or_else(|| stable_id(&display_name, instance_id))
        } else {
            stable_id(&display_name, instance_id)
        };

        let device = PeripheralInfo {
            id,
            name: display_name,
            kind: kind_of(name, record.class.as_deref(), record.class_of_device).to_string(),
            connection,
            vendor: record
                .manufacturer
                .as_deref()
                .map(str::trim)
                .filter(|vendor| !vendor.is_empty())
                .map(str::to_string),
            model: None,
            serial: None,
            // PnP 枚举只返回在场设备；读不到 IsConnected 时按在场处理。
            connected: record.connected.unwrap_or(true),
            battery: classic_battery(record),
        };

        // 仅蓝牙设备按地址去重；其他设备保持原有的名称 + 连接方式规则。
        let key = if is_bluetooth {
            bluetooth::dedupe_key(&device)
        } else {
            format!("{}|{}", device.name.to_lowercase(), device.connection.kind)
        };
        let name_key = is_bluetooth.then(|| bluetooth_name_key(&device.name));

        let position = positions.get(&key).copied().or_else(|| {
            name_key
                .as_ref()
                .and_then(|name_key| bluetooth_by_name.get(name_key).copied())
        });

        match position {
            Some(position) => {
                if is_bluetooth {
                    let existing = std::mem::take(&mut scan.devices[position]);
                    scan.devices[position] = bluetooth::merge_two(existing, device);
                    let merged = &scan.devices[position];
                    positions.insert(key, position);
                    // 合并后地址/名称可能变化，同步刷新两个索引。
                    positions.insert(bluetooth::dedupe_key(merged), position);
                    if let Some(name_key) = name_key {
                        bluetooth_by_name.insert(name_key, position);
                    }
                    bluetooth_by_name.insert(bluetooth_name_key(&merged.name), position);
                } else if completeness(&device) > completeness(&scan.devices[position]) {
                    scan.devices[position] = device;
                }
            }
            None => {
                let position = scan.devices.len();
                positions.insert(key, position);
                if let Some(name_key) = name_key {
                    bluetooth_by_name.insert(name_key, position);
                }
                scan.devices.push(device);
            }
        }
    }

    // 用同地址汇总的电量补齐仍无电池的设备；已有电量绝不覆盖。
    for device in &mut scan.devices {
        if device.battery.is_some() {
            continue;
        }
        let Some(address) = bluetooth::normalize_address(&device.id) else {
            continue;
        };
        let Some(&percent) = bluetooth_batteries.get(&address) else {
            continue;
        };
        device.battery = Some(BatteryInfo {
            percent: Some(percent),
            charging: false,
            source: bluetooth::SOURCE_CLASSIC_BT.to_string(),
            updated_at: Some(now_ms()),
            stale: false,
        });
    }

    scan
}

/// 蓝牙名称索引键：忽略大小写与空白。
fn bluetooth_name_key(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

/// 实例 ID 为空时回退到名称，保证设备仍有稳定标识。
fn stable_id(name: &str, instance_id: &str) -> String {
    if instance_id.is_empty() {
        name.to_string()
    } else {
        instance_id.to_string()
    }
}

/// 按名称把 BLE 电量合并到蓝牙外设；已有经典蓝牙电量的设备不覆盖。
pub fn apply_ble_batteries(scan: &mut PeripheralScan, batteries: &[BleBattery]) {
    for device in &mut scan.devices {
        if device.battery.is_some() || device.connection.kind != "bluetooth" {
            continue;
        }
        let name = device.name.trim().to_lowercase();
        let Some(reading) = batteries
            .iter()
            .find(|battery| battery.name.trim().to_lowercase() == name)
        else {
            continue;
        };
        device.battery = Some(BatteryInfo {
            percent: Some(reading.percent),
            charging: false,
            source: "ble_gatt".to_string(),
            updated_at: Some(now_ms()),
            stale: false,
        });
    }
}

/// 连接方式分类：蓝牙 → bluetooth/high，USB → usb/high，其余 unknown/low。
pub fn connection_of(record: &PnPDeviceRecord) -> ConnectionInfo {
    let instance = record.instance_id.trim().to_lowercase();
    let class = record.class.as_deref().unwrap_or("").trim().to_lowercase();

    if instance.starts_with("bthenum\\") || instance.starts_with("bthle\\") || class == "bluetooth"
    {
        return ConnectionInfo {
            kind: "bluetooth".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        };
    }
    if instance.starts_with("usb\\")
        || instance.starts_with("usbstor\\")
        || class == "usb"
        || class == "usbdevice"
    {
        return ConnectionInfo {
            kind: "usb".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        };
    }
    // HID 子节点不直接暴露总线：蓝牙 HID 的 InstanceId 带 HID over GATT/Bluetooth
    // 服务 GUID，其余按 USB HID 处理；属于间接推断，置信度降为 medium。
    if instance.starts_with("hid\\") {
        let bluetooth_hid = instance.contains("00001124") || instance.contains("00001812");
        return ConnectionInfo {
            kind: if bluetooth_hid { "bluetooth" } else { "usb" }.to_string(),
            evidence: "system".to_string(),
            confidence: "medium".to_string(),
        };
    }
    ConnectionInfo {
        kind: "unknown".to_string(),
        evidence: "system".to_string(),
        confidence: "low".to_string(),
    }
}

/// 设备类别：优先蓝牙 Class of Device，其次名称关键字，最后 PnP 设备类。
pub fn kind_of(name: &str, class: Option<&str>, class_of_device: Option<u32>) -> &'static str {
    if let Some(kind) = class_of_device.and_then(kind_from_class_of_device) {
        return kind;
    }

    let lower = name.to_lowercase();
    if lower.contains("keyboard") || lower.contains("键盘") {
        return "keyboard";
    }
    if lower.contains("mouse") || lower.contains("鼠标") {
        return "mouse";
    }
    if lower.contains("airpods")
        || lower.contains("headset")
        || lower.contains("headphone")
        || lower.contains("耳机")
    {
        return "headset";
    }
    if lower.contains("speaker") || lower.contains("audio") || lower.contains("音箱") {
        return "speaker";
    }
    if lower.contains("display") || lower.contains("monitor") || lower.contains("显示器") {
        return "display";
    }
    if lower.contains("gamepad") || lower.contains("controller") || lower.contains("手柄") {
        return "gamepad";
    }

    match class.unwrap_or("").trim().to_lowercase().as_str() {
        "mouse" => "mouse",
        "keyboard" => "keyboard",
        "monitor" | "display" => "display",
        "audioendpoint" | "media" => "speaker",
        _ => "other",
    }
}

/// 蓝牙 Class of Device 的外设主类（0x05）中解析键盘/鼠标。
pub fn kind_from_class_of_device(class_of_device: u32) -> Option<&'static str> {
    let major = (class_of_device >> 8) & 0x1f;
    if major != 0x05 {
        return None;
    }
    let minor = (class_of_device >> 2) & 0x3f;
    // 外设主类下 bit5 = 指针设备，bit4 = 键盘。
    if minor & 0x20 != 0 {
        Some("mouse")
    } else if minor & 0x10 != 0 {
        Some("keyboard")
    } else {
        None
    }
}

/// 解析经典蓝牙电量属性：单字节百分比或 4 字节小端整数。
pub fn parse_classic_battery(bytes: &[u8]) -> Option<f64> {
    let value = match bytes.len() {
        1 => bytes[0] as u32,
        4..=8 => u32::from_le_bytes(bytes[..4].try_into().ok()?),
        _ => return None,
    };
    (value <= 100).then_some(value as f64)
}

/// 解析 BLE Battery Level（`0x2A19`）：单字节 0–100。
pub fn parse_ble_battery(bytes: &[u8]) -> Option<f64> {
    bytes
        .first()
        .copied()
        .filter(|level| *level <= 100)
        .map(f64::from)
}

fn classic_battery(record: &PnPDeviceRecord) -> Option<BatteryInfo> {
    let percent = record.classic_battery?;
    Some(BatteryInfo {
        percent: Some(percent),
        charging: false,
        source: "classic_bt".to_string(),
        updated_at: Some(now_ms()),
        stale: false,
    })
}

fn completeness(device: &PeripheralInfo) -> i32 {
    let mut score = 0;
    if device.vendor.is_some() {
        score += 1;
    }
    if device.battery.is_some() {
        score += 2;
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &str, class: &str, instance: &str) -> PnPDeviceRecord {
        PnPDeviceRecord {
            friendly_name: Some(name.to_string()),
            class: Some(class.to_string()),
            manufacturer: Some("Logitech".to_string()),
            instance_id: instance.to_string(),
            connected: Some(true),
            classic_battery: None,
            class_of_device: None,
        }
    }

    #[test]
    fn parses_single_and_multiple_powershell_objects() {
        let single = parse_powershell_json(
            r#"{"FriendlyName":"MX Master 3","Class":"Bluetooth","InstanceId":"BTHENUM\\DEV_1234"}"#,
        );
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].friendly_name.as_deref(), Some("MX Master 3"));
        assert_eq!(single[0].class.as_deref(), Some("Bluetooth"));
        assert_eq!(single[0].instance_id, r"BTHENUM\DEV_1234");

        let multiple = parse_powershell_json(
            r#"[{"FriendlyName":"MX Keys","Class":"Keyboard","InstanceId":"USB\\VID_046D"},
                {"FriendlyName":null,"Class":"Mouse","InstanceId":"HID\\VID_046D"}]"#,
        );
        assert_eq!(multiple.len(), 2);
        assert_eq!(multiple[1].friendly_name, None);
    }

    #[test]
    fn empty_or_invalid_powershell_output_returns_empty() {
        assert!(parse_powershell_json("").is_empty());
        assert!(parse_powershell_json("not json").is_empty());
        assert!(parse_powershell_json("[]").is_empty());
    }

    #[test]
    fn filters_internal_bus_hub_and_sensor_devices() {
        assert_eq!(
            decide(&record(
                "PCI Express Root Complex",
                "System",
                r"ROOT\PCI_HAL\0000"
            )),
            RecordDecision::Exclude
        );
        assert_eq!(
            decide(&record("SM Bus Controller", "System", r"SWD\MSFT_KERNEL")),
            RecordDecision::Exclude
        );
        assert_eq!(
            decide(&record(
                "USB Root Hub (USB 3.0)",
                "USB",
                r"USB\ROOT_HUB30\4"
            )),
            RecordDecision::Exclude
        );
        assert_eq!(
            decide(&record("HID Sensor Collection", "Sensor", r"HID\SENSOR\1")),
            RecordDecision::Exclude
        );
        assert_eq!(
            decide(&record("Virtual Keyboard", "HIDClass", r"HID\VIRTUAL\1")),
            RecordDecision::Exclude
        );
    }

    #[test]
    fn keeps_external_peripheral_classes() {
        assert_eq!(
            decide(&record("MX Master 3", "Mouse", r"HID\VID_046D&PID_C52B")),
            RecordDecision::Include
        );
        assert_eq!(
            decide(&record("MX Keys", "Keyboard", r"HID\VID_046D&PID_C52B")),
            RecordDecision::Include
        );
        assert_eq!(
            decide(&record(
                "USB Audio Device",
                "AudioEndpoint",
                r"USB\VID_1234&PID_5678"
            )),
            RecordDecision::Include
        );
        assert_eq!(
            decide(&record("Studio Display", "Monitor", r"DISPLAY\GSM5B7F")),
            RecordDecision::Include
        );
    }

    #[test]
    fn unnamed_or_unrelated_devices_are_ignored() {
        let mut unnamed = record("", "Mouse", r"HID\VID_046D");
        unnamed.friendly_name = None;
        assert_eq!(decide(&unnamed), RecordDecision::Ignore);

        assert_eq!(
            decide(&record(
                "Intel Management Engine",
                "System",
                r"PCI\VEN_8086"
            )),
            RecordDecision::Ignore
        );
        // USB 总线上但不在白名单类里的节点计入隐藏设备。
        assert_eq!(
            decide(&record("USB Serial Device", "Ports", r"USB\VID_0403")),
            RecordDecision::Exclude
        );
    }

    #[test]
    fn classifies_connections() {
        let bluetooth = connection_of(&record("MX Master 3", "Mouse", r"BTHENUM\DEV_1234"));
        assert_eq!(bluetooth.kind, "bluetooth");
        assert_eq!(bluetooth.evidence, "system");
        assert_eq!(bluetooth.confidence, "high");

        let usb = connection_of(&record("MX Keys", "Keyboard", r"USB\VID_046D&PID_C52B"));
        assert_eq!(usb.kind, "usb");
        assert_eq!(usb.confidence, "high");

        let hid = connection_of(&record(
            "HID-compliant mouse",
            "Mouse",
            r"HID\VID_046D&PID_C52B",
        ));
        assert_eq!(hid.kind, "usb");
        assert_eq!(hid.confidence, "medium");

        let bluetooth_hid = connection_of(&record(
            "Bluetooth HID device",
            "HIDClass",
            r"HID\{00001124-0000-1000-8000-00805F9B34FB}_VID&0001046D",
        ));
        assert_eq!(bluetooth_hid.kind, "bluetooth");
        assert_eq!(bluetooth_hid.confidence, "medium");

        let unknown = connection_of(&record("Studio Display", "Monitor", r"DISPLAY\GSM5B7F"));
        assert_eq!(unknown.kind, "unknown");
        assert_eq!(unknown.confidence, "low");
    }

    #[test]
    fn classifies_kind_from_name_class_and_bluetooth_cod() {
        assert_eq!(kind_of("MX Master 3", Some("Mouse"), None), "mouse");
        assert_eq!(kind_of("MX Keys", Some("Keyboard"), None), "keyboard");
        assert_eq!(kind_of("Studio Display", Some("Monitor"), None), "display");
        assert_eq!(kind_of("Unknown", Some("HIDClass"), None), "other");
        // 外设主类 0x05 + 指针设备位（CoD 0x0580）。
        assert_eq!(kind_of("MX", Some("Bluetooth"), Some(0x0580)), "mouse");
        // 外设主类 0x05 + 键盘位（CoD 0x0540）。
        assert_eq!(kind_of("MX", Some("Bluetooth"), Some(0x0540)), "keyboard");
    }

    #[test]
    fn parses_battery_values() {
        assert_eq!(parse_classic_battery(&[85]), Some(85.0));
        assert_eq!(parse_classic_battery(&[85, 0, 0, 0]), Some(85.0));
        assert_eq!(parse_classic_battery(&[0]), Some(0.0));
        assert_eq!(parse_classic_battery(&[101]), None);
        assert_eq!(parse_classic_battery(&[]), None);

        assert_eq!(parse_ble_battery(&[80]), Some(80.0));
        assert_eq!(parse_ble_battery(&[0]), Some(0.0));
        assert_eq!(parse_ble_battery(&[101]), None);
        assert_eq!(parse_ble_battery(&[]), None);
    }

    #[test]
    fn builds_scan_with_classic_battery_and_hidden_count() {
        let mut mouse = record("MX Master 3", "Bluetooth", r"BTHENUM\DEV_1234");
        mouse.classic_battery = Some(85.0);

        let scan = build_scan(&[
            mouse,
            record("USB Root Hub", "USB", r"USB\ROOT_HUB30\4"),
            record("PCI Express Root Complex", "System", r"ROOT\PCI_HAL\0000"),
        ]);

        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.hidden_device_count, 2);
        let device = &scan.devices[0];
        assert_eq!(device.name, "MX Master 3");
        assert_eq!(device.connection.kind, "bluetooth");
        assert_eq!(device.vendor.as_deref(), Some("Logitech"));
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(85.0));
        assert_eq!(battery.source, "classic_bt");
        assert!(!battery.stale);
    }

    #[test]
    fn deduplicates_same_name_and_connection_keeping_battery() {
        let plain = record("MX Master 3", "Bluetooth", r"BTHENUM\DEV_1234");
        let mut with_battery = record("MX Master 3", "Bluetooth", r"BTHENUM\DEV_1234&COL01");
        with_battery.classic_battery = Some(70.0);

        let scan = build_scan(&[plain, with_battery]);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(
            scan.devices[0].battery.as_ref().and_then(|b| b.percent),
            Some(70.0)
        );
    }

    #[test]
    fn applies_ble_battery_only_when_missing() {
        let classic = {
            let mut item = record("MX Master 3", "Bluetooth", r"BTHENUM\DEV_1234");
            item.classic_battery = Some(85.0);
            item
        };
        let ble_only = record("MX Keys", "Bluetooth", r"BTHLE\DEV_5678");
        let mut scan = build_scan(&[classic, ble_only]);

        apply_ble_batteries(
            &mut scan,
            &[
                BleBattery {
                    name: "mx master 3".to_string(),
                    percent: 60.0,
                },
                BleBattery {
                    name: "MX Keys".to_string(),
                    percent: 55.0,
                },
            ],
        );

        let master = scan
            .devices
            .iter()
            .find(|device| device.name == "MX Master 3")
            .expect("master");
        assert_eq!(
            master
                .battery
                .as_ref()
                .map(|battery| battery.source.as_str()),
            Some("classic_bt")
        );

        let keys = scan
            .devices
            .iter()
            .find(|device| device.name == "MX Keys")
            .expect("keys");
        let battery = keys.battery.as_ref().expect("ble battery");
        assert_eq!(battery.percent, Some(55.0));
        assert_eq!(battery.source, "ble_gatt");
    }

    #[test]
    fn disconnected_property_is_propagated() {
        let mut item = record("MX Keys", "Keyboard", r"BTHENUM\DEV_5678");
        item.connected = Some(false);
        let scan = build_scan(&[item]);
        assert!(!scan.devices[0].connected);
    }

    #[test]
    fn bluetooth_id_uses_normalized_address() {
        let scan = build_scan(&[record(
            "Magic Keyboard",
            "Keyboard",
            r"BTHENUM\DEV_AABBCCDDEEFF",
        )]);
        assert_eq!(scan.devices[0].id, "AABBCCDDEEFF");
        assert_eq!(scan.devices[0].connection.kind, "bluetooth");
    }

    #[test]
    fn merges_bluetooth_parent_and_same_address_hid_child() {
        let parent = record("Magic Keyboard", "Bluetooth", r"BTHENUM\DEV_AABBCCDDEEFF");
        let mut child = record(
            "Magic Keyboard",
            "HIDClass",
            r"BTHENUM\DEV_AABBCCDDEEFF&COL01",
        );
        child.classic_battery = Some(66.0);

        let scan = build_scan(&[parent, child]);
        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "AABBCCDDEEFF");
        assert_eq!(device.connection.kind, "bluetooth");
        assert_eq!(
            device.battery.as_ref().and_then(|battery| battery.percent),
            Some(66.0)
        );
    }

    #[test]
    fn keeps_ble_keyboard_without_battery() {
        let scan = build_scan(&[record("MX Keys", "Keyboard", r"BTHLE\DEV_112233445566")]);
        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "112233445566");
        assert_eq!(device.connection.kind, "bluetooth");
        assert!(device.battery.is_none());
    }

    #[test]
    fn merges_bluetooth_parent_with_hid_child_without_address_by_name() {
        let parent = record("Magic Keyboard", "Bluetooth", r"BTHENUM\DEV_AABBCCDDEEFF");
        let mut child = record(
            "Magic Keyboard",
            "HIDClass",
            r"HID\{00001124-0000-1000-8000-00805F9B34FB}_VID&0001046D",
        );
        child.classic_battery = Some(66.0);

        let scan = build_scan(&[parent, child]);
        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "AABBCCDDEEFF");
        assert_eq!(device.connection.kind, "bluetooth");
        assert_eq!(
            device.battery.as_ref().and_then(|battery| battery.percent),
            Some(66.0)
        );
    }

    #[test]
    fn merges_same_name_bluetooth_records_without_address() {
        let first = record("MX Keys", "Bluetooth", r"BTHENUM\DEV_1234");
        let second = record("MX Keys", "Bluetooth", r"BTHENUM\DEV_5678");

        let scan = build_scan(&[first, second]);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].name, "MX Keys");
    }

    #[test]
    fn merges_same_name_bluetooth_records_with_different_addresses() {
        let first = record("MX Keys", "Keyboard", r"BTHENUM\DEV_AABBCCDDEEFF");
        let second = record("MX Keys", "Keyboard", r"BTHENUM\DEV_112233445566");

        let scan = build_scan(&[first, second]);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].id, "AABBCCDDEEFF");
    }

    #[test]
    fn disconnected_bluetooth_record_keeps_address_id() {
        let mut item = record("MX Keys", "Keyboard", r"BTHENUM\DEV_AABBCCDDEEFE");
        item.connected = Some(false);

        let scan = build_scan(&[item]);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].id, "AABBCCDDEEFE");
        assert!(!scan.devices[0].connected);
    }

    /// 实机台账里的 FreeBuds Pro 节点：只有 Class 为 System 的 HFP 节点带电量。
    fn freebuds_records() -> Vec<PnPDeviceRecord> {
        let mut hfp = record(
            "HUAWEI FreeBuds Pro Hands-Free AG Audio",
            "System",
            r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_HCIBYPASS_LOCALMFG&0002\7&A22F447&2&9098380A8DCE_C00000000",
        );
        hfp.classic_battery = Some(100.0);

        vec![
            hfp,
            record(
                "HUAWEI FreeBuds Pro",
                "MEDIA",
                r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}_LOCALMFG&0002\7&A22F447&2&9098380A8DCE_C00000000",
            ),
            record(
                "HUAWEI FreeBuds Pro",
                "Bluetooth",
                r"BTHENUM\DEV_9098380A8DCE\7&A22F447&2&BLUETOOTHDEVICE_9098380A8DCE",
            ),
            record(
                "HUAWEI FreeBuds Pro Avrcp 传输",
                "Bluetooth",
                r"BTHENUM\{0000110E-0000-1000-8000-00805F9B34FB}_LOCALMFG&0002\7&A22F447&2&9098380A8DCE_C00000000",
            ),
            record(
                "HUAWEI FreeBuds Pro Avrcp 传输",
                "Bluetooth",
                r"BTHENUM\{0000110C-0000-1000-8000-00805F9B34FB}_LOCALMFG&0002\7&A22F447&2&9098380A8DCE_C00000000",
            ),
        ]
    }

    #[test]
    fn merges_freebuds_nodes_and_fills_battery_from_filtered_hfp() {
        let scan = build_scan(&freebuds_records());

        assert_eq!(scan.devices.len(), 1);
        // HFP 节点被 decide() 过滤，但它的电量仍按地址补给最终设备。
        assert_eq!(scan.hidden_device_count, 1);
        let device = &scan.devices[0];
        assert_eq!(device.name, "HUAWEI FreeBuds Pro");
        assert_eq!(device.id, "9098380A8DCE");
        assert_eq!(device.connection.kind, "bluetooth");
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(100.0));
        assert_eq!(battery.source, "classic_bt");
        assert!(!battery.stale);
    }

    #[test]
    fn keeps_existing_battery_over_address_fallback() {
        let mut included = record("MX Keys", "Bluetooth", r"BTHENUM\DEV_AABBCCDDEEFF");
        included.classic_battery = Some(60.0);
        let mut filtered = record(
            "MX Keys Hands-Free",
            "System",
            r"BTHENUM\DEV_AABBCCDDEEFF&COL01",
        );
        filtered.classic_battery = Some(100.0);

        let scan = build_scan(&[included, filtered]);

        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.hidden_device_count, 1);
        assert_eq!(
            scan.devices[0]
                .battery
                .as_ref()
                .and_then(|battery| battery.percent),
            Some(60.0)
        );
    }

    #[test]
    fn same_address_nodes_without_battery_keep_none() {
        let scan = build_scan(&[
            record("MX Keys", "Bluetooth", r"BTHENUM\DEV_AABBCCDDEEFF"),
            record("MX Keys", "Bluetooth", r"BTHENUM\DEV_AABBCCDDEEFF&COL01"),
        ]);

        assert_eq!(scan.devices.len(), 1);
        assert!(scan.devices[0].battery.is_none());
    }

    #[test]
    fn normal_bluetooth_names_are_not_rewritten() {
        assert_eq!(bluetooth::normalize_bluetooth_name("MX Keys"), "MX Keys");

        let scan = build_scan(&[
            record("MX Keys", "Bluetooth", r"BTHENUM\DEV_AABBCCDDEEFF"),
            record("MX Keys", "Keyboard", r"BTHENUM\DEV_AABBCCDDEEFF&COL01"),
        ]);

        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].name, "MX Keys");
    }
}
