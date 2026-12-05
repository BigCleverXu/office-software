//! macOS 外设采集：解析 `system_profiler` 的蓝牙、USB 与显示器数据。
//!
//! 解析函数与指令执行分离，便于用固定 fixture 做单元测试。

use serde_json::{Map, Value};

use crate::models::now_ms;
use crate::modules::devices::model::{BatteryInfo, ConnectionInfo, PeripheralInfo};

use super::super::run_command;
use super::super::Section;
use super::PeripheralScan;

const HIDDEN_KEYWORDS: [&str; 8] = [
    "internal", "trackpad", "ibridge", "hub", "bus", "bridge", "root", "virtual",
];

const BATTERY_KEYS: [&str; 5] = [
    "device_batteryLevel",
    "device_batteryPercent",
    "device_batteryLevelLeft",
    "device_batteryLevelRight",
    "device_batteryLevelCase",
];

pub fn collect() -> Section<PeripheralScan> {
    let mut warnings = Vec::new();
    let mut scans = Vec::new();
    let mut succeeded = 0;

    match load("SPBluetoothDataType", "蓝牙设备") {
        Ok(value) => {
            succeeded += 1;
            scans.push(parse_bluetooth(&value));
        }
        Err(warning) => warnings.push(warning),
    }
    match load("SPUSBDataType", "USB 设备") {
        Ok(value) => {
            succeeded += 1;
            scans.push(parse_usb(&value));
        }
        Err(warning) => warnings.push(warning),
    }
    match load("SPDisplaysDataType", "显示器列表") {
        Ok(value) => {
            succeeded += 1;
            scans.push(parse_displays(&value));
        }
        Err(warning) => warnings.push(warning),
    }

    if succeeded == 0 {
        return Section {
            data: None,
            failed: true,
            warnings,
        };
    }

    Section {
        data: Some(PeripheralScan::merge(scans)),
        failed: false,
        warnings,
    }
}

fn load(data_type: &str, label: &str) -> Result<Value, String> {
    let text = run_command("system_profiler", &[data_type, "-json"])
        .map_err(|error| format!("读取{label}失败：{error}"))?;
    serde_json::from_str(&text).map_err(|error| format!("解析{label}失败：{error}"))
}

// ---------------------------------------------------------------- 蓝牙

pub fn parse_bluetooth(value: &Value) -> PeripheralScan {
    let mut scan = PeripheralScan::default();
    if let Some(root) = value.get("SPBluetoothDataType") {
        walk_bluetooth(root, None, &mut scan);
    }
    scan
}

fn walk_bluetooth(value: &Value, fallback_name: Option<&str>, scan: &mut PeripheralScan) {
    match value {
        Value::Array(items) => {
            for item in items {
                walk_bluetooth(item, fallback_name, scan);
            }
        }
        Value::Object(map) => {
            if has_bluetooth_device_fields(map) {
                if let Some(device) = bluetooth_device(map, fallback_name) {
                    if is_hidden(map, &device.name) {
                        scan.hidden_device_count += 1;
                    } else {
                        scan.devices.push(device);
                    }
                }
            } else {
                for (key, child) in map {
                    walk_bluetooth(child, Some(key), scan);
                }
            }
        }
        _ => {}
    }
}

fn has_bluetooth_device_fields(map: &Map<String, Value>) -> bool {
    map.contains_key("_name")
        || map.contains_key("device_address")
        || map.contains_key("device_minorType")
        || map.keys().any(|key| key.starts_with("device_battery"))
}

fn bluetooth_device(
    map: &Map<String, Value>,
    fallback_name: Option<&str>,
) -> Option<PeripheralInfo> {
    let name = text_of(map.get("_name"))
        .or_else(|| fallback_name.and_then(non_empty_str))
        .filter(|name| !name.is_empty())?;

    let address = text_of(map.get("device_address"));
    let serial = text_of(map.get("device_serial_num"));
    let id = address
        .clone()
        .or_else(|| serial.clone())
        .unwrap_or_else(|| name.clone());

    let minor_type = text_of(map.get("device_minorType")).unwrap_or_default();
    let kind = kind_of(&format!("{minor_type} {name}"));

    Some(PeripheralInfo {
        id,
        name,
        kind: kind.to_string(),
        connection: ConnectionInfo {
            kind: "bluetooth".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        },
        vendor: text_of(map.get("device_manufacturer")),
        model: text_of(map.get("device_model")),
        serial,
        connected: true,
        battery: bluetooth_battery(map),
    })
}

fn bluetooth_battery(map: &Map<String, Value>) -> Option<BatteryInfo> {
    BATTERY_KEYS
        .iter()
        .find_map(|key| map.get(*key).and_then(battery_from_value))
}

fn battery_from_value(value: &Value) -> Option<BatteryInfo> {
    let text = match value {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    if text.is_empty() {
        return None;
    }

    let lower = text.to_lowercase();
    Some(BatteryInfo {
        percent: parse_percent(&text),
        charging: lower.contains("charging") || lower.contains("充电"),
        source: "system_profiler".to_string(),
        updated_at: Some(now_ms()),
        stale: false,
    })
}

fn parse_percent(text: &str) -> Option<f64> {
    let cleaned: String = text
        .chars()
        .filter(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == '-')
        .collect();
    let value = cleaned.parse::<f64>().ok()?;
    (0.0..=100.0).contains(&value).then_some(value)
}

// ---------------------------------------------------------------- USB

pub fn parse_usb(value: &Value) -> PeripheralScan {
    let mut scan = PeripheralScan::default();
    if let Some(root) = value.get("SPUSBDataType") {
        walk_usb(root, &mut scan);
    }
    scan
}

fn walk_usb(value: &Value, scan: &mut PeripheralScan) {
    match value {
        Value::Array(items) => {
            for item in items {
                walk_usb(item, scan);
            }
        }
        Value::Object(map) => {
            let name = text_of(map.get("_name"));
            let children = map.get("_items");

            if truthy(map.get("built_in")) {
                scan.hidden_device_count += 1;
                return;
            }

            let internal = name.as_deref().map(is_internal_name).unwrap_or(false);
            if internal {
                scan.hidden_device_count += 1;
                return;
            }

            if let Some(children) = children {
                walk_usb(children, scan);
                return;
            }

            let Some(name) = name else {
                return;
            };
            if name.trim().is_empty() {
                return;
            }
            if name_matches(&name, &HIDDEN_KEYWORDS) {
                scan.hidden_device_count += 1;
                return;
            }

            scan.devices.push(usb_device(map, &name));
        }
        _ => {}
    }
}

fn usb_device(map: &Map<String, Value>, name: &str) -> PeripheralInfo {
    let serial = text_of(map.get("serial_num"));
    let id = serial.clone().unwrap_or_else(|| name.to_string());

    PeripheralInfo {
        id,
        name: name.to_string(),
        kind: kind_of(name).to_string(),
        connection: ConnectionInfo {
            kind: "usb".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        },
        vendor: text_of(map.get("manufacturer")),
        model: None,
        serial,
        connected: true,
        battery: None,
    }
}

// ---------------------------------------------------------------- 显示器

pub fn parse_displays(value: &Value) -> PeripheralScan {
    let mut scan = PeripheralScan::default();
    let Some(entries) = value.get("SPDisplaysDataType").and_then(Value::as_array) else {
        return scan;
    };

    for entry in entries {
        let Some(displays) = entry.get("spdisplays_ndrvs").and_then(Value::as_array) else {
            continue;
        };
        for display in displays {
            let Some(map) = display.as_object() else {
                continue;
            };
            let Some(name) = text_of(map.get("_name")) else {
                continue;
            };
            let lower = name.to_lowercase();
            if lower.contains("built-in") || lower.contains("内置") {
                scan.hidden_device_count += 1;
                continue;
            }

            let serial = text_of(map.get("_spdisplays_display-serial-number"));
            let id = serial.clone().unwrap_or_else(|| name.clone());

            scan.devices.push(PeripheralInfo {
                id,
                name,
                kind: "display".to_string(),
                connection: ConnectionInfo {
                    kind: "usb".to_string(),
                    evidence: "system".to_string(),
                    confidence: "medium".to_string(),
                },
                vendor: None,
                model: None,
                serial,
                connected: true,
                battery: None,
            });
        }
    }

    scan
}

// ---------------------------------------------------------------- 公共工具

fn is_hidden(map: &Map<String, Value>, name: &str) -> bool {
    truthy(map.get("built_in")) || is_internal_name(name) || name_matches(name, &HIDDEN_KEYWORDS)
}

fn is_internal_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("internal") || lower.contains("trackpad") || lower.contains("ibridge")
}

fn name_matches(name: &str, keywords: &[&str]) -> bool {
    let lower = name.to_lowercase();
    keywords.iter().any(|keyword| lower.contains(keyword))
}

/// 保留现有分类逻辑，并补充 `headphone` 等常见 `device_minorType` 取值。
pub fn kind_of(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.contains("keyboard") || lower.contains("键盘") {
        "keyboard"
    } else if lower.contains("mouse") || lower.contains("鼠标") {
        "mouse"
    } else if lower.contains("airpods")
        || lower.contains("headset")
        || lower.contains("headphone")
        || lower.contains("耳机")
    {
        "headset"
    } else if lower.contains("speaker") || lower.contains("audio") || lower.contains("音箱") {
        "speaker"
    } else if lower.contains("display") || lower.contains("monitor") {
        "display"
    } else if lower.contains("gamepad") || lower.contains("controller") {
        "gamepad"
    } else {
        "other"
    }
}

fn text_of(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn non_empty_str(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) => {
            let lower = value.to_lowercase();
            lower == "true" || lower == "yes" || lower.contains("built_in")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bluetooth_payload(device_connected: Value) -> Value {
        json!({
            "SPBluetoothDataType": [{
                "controller_properties": { "controller_chipset": "BCM_4388C2" },
                "device_connected": device_connected
            }]
        })
    }

    #[test]
    fn bluetooth_array_with_device_name_key() {
        let value = bluetooth_payload(json!([{
            "MX Master 3": {
                "device_address": "aa-bb-cc-dd",
                "device_minorType": "mouse",
                "device_manufacturer": "Logitech",
                "device_batteryPercent": 85
            }
        }]));

        let scan = parse_bluetooth(&value);
        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "aa-bb-cc-dd");
        assert_eq!(device.name, "MX Master 3");
        assert_eq!(device.kind, "mouse");
        assert_eq!(device.vendor.as_deref(), Some("Logitech"));
        assert_eq!(device.connection.kind, "bluetooth");
        assert_eq!(device.connection.evidence, "system");
        assert_eq!(device.connection.confidence, "high");
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(85.0));
        assert!(!battery.charging);
        assert_eq!(battery.source, "system_profiler");
        assert!(battery.updated_at.is_some());
        assert!(!battery.stale);
        assert_eq!(scan.hidden_device_count, 0);
    }

    #[test]
    fn bluetooth_object_with_name_and_percent_string() {
        let value = bluetooth_payload(json!({
            "device_address": "11-22-33",
            "_name": "Magic Keyboard",
            "device_minorType": "keyboard",
            "device_batteryLevel": "85%"
        }));

        let scan = parse_bluetooth(&value);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].id, "11-22-33");
        assert_eq!(scan.devices[0].name, "Magic Keyboard");
        assert_eq!(scan.devices[0].kind, "keyboard");
        assert_eq!(
            scan.devices[0]
                .battery
                .as_ref()
                .and_then(|battery| battery.percent),
            Some(85.0)
        );
    }

    #[test]
    fn bluetooth_battery_falls_back_to_left_then_right_then_case() {
        let value = bluetooth_payload(json!([{
            "_name": "AirPods Pro",
            "device_minorType": "headphones",
            "device_batteryLevelLeft": "80%",
            "device_batteryLevelRight": 60,
            "device_batteryLevelCase": "95%"
        }]));

        let scan = parse_bluetooth(&value);
        assert_eq!(scan.devices[0].kind, "headset");
        let battery = scan.devices[0].battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(80.0));
        assert!(!battery.charging);
    }

    #[test]
    fn bluetooth_charging_text_is_detected() {
        let value = bluetooth_payload(json!([{
            "_name": "MX Anywhere",
            "device_batteryLevel": "charging"
        }]));

        let scan = parse_bluetooth(&value);
        let battery = scan.devices[0].battery.as_ref().expect("battery");
        assert_eq!(battery.percent, None);
        assert!(battery.charging);
    }

    #[test]
    fn bluetooth_without_battery_has_none() {
        let value = bluetooth_payload(json!([{
            "_name": "MX Keys",
            "device_minorType": "keyboard"
        }]));

        let scan = parse_bluetooth(&value);
        assert!(scan.devices[0].battery.is_none());
    }

    #[test]
    fn bluetooth_filters_internal_devices() {
        let value = bluetooth_payload(json!([
            { "MX Master 3": { "device_address": "aa-bb-cc-dd", "device_minorType": "mouse" } },
            { "_name": "iBridge" },
            { "_name": "Trackpad" }
        ]));

        let scan = parse_bluetooth(&value);
        assert_eq!(
            scan.devices
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
            vec!["MX Master 3"]
        );
        assert_eq!(scan.hidden_device_count, 2);
    }

    fn usb_payload(items: Value) -> Value {
        json!({
            "SPUSBDataType": [{
                "_name": "USB 3.1 Bus",
                "_items": items
            }]
        })
    }

    #[test]
    fn usb_recurses_items_and_keeps_external_devices() {
        let value = usb_payload(json!([
            { "_name": "USB Receiver", "manufacturer": "Logitech", "serial_num": "SN123" },
            { "_name": "Mass Storage Device", "manufacturer": "Generic", "serial_num": "DISK1" },
            {
                "_name": "Hub",
                "_items": [
                    { "_name": "2.4G Wireless Mouse", "manufacturer": "Dell", "serial_num": "" }
                ]
            }
        ]));

        let scan = parse_usb(&value);
        assert_eq!(scan.hidden_device_count, 0);
        assert_eq!(scan.devices.len(), 3);

        assert_eq!(scan.devices[0].id, "SN123");
        assert_eq!(scan.devices[0].name, "USB Receiver");
        assert_eq!(scan.devices[0].kind, "other");
        assert_eq!(scan.devices[0].vendor.as_deref(), Some("Logitech"));
        assert_eq!(scan.devices[0].connection.kind, "usb");
        assert_eq!(scan.devices[0].connection.confidence, "high");

        assert_eq!(scan.devices[1].id, "DISK1");
        assert_eq!(scan.devices[1].name, "Mass Storage Device");

        assert_eq!(scan.devices[2].id, "2.4G Wireless Mouse");
        assert_eq!(scan.devices[2].kind, "mouse");
        assert_eq!(scan.devices[2].vendor.as_deref(), Some("Dell"));
        assert_eq!(scan.devices[2].serial, None);
    }

    #[test]
    fn usb_filters_internal_keyboard_and_built_in() {
        let value = usb_payload(json!([
            { "_name": "Apple Internal Keyboard / Trackpad", "manufacturer": "Apple Inc.", "serial_num": "INT-1" },
            { "_name": "USB Receiver", "manufacturer": "Logitech", "serial_num": "SN123" },
            { "_name": "FaceTime HD Camera", "built_in": true }
        ]));

        let scan = parse_usb(&value);
        assert_eq!(
            scan.devices
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
            vec!["USB Receiver"]
        );
        assert_eq!(scan.hidden_device_count, 2);
    }

    #[test]
    fn display_filters_built_in_and_keeps_external() {
        let value = json!({
            "SPDisplaysDataType": [{
                "_name": "Apple M4",
                "spdisplays_ndrvs": [
                    { "_name": "Built-in Retina Display" },
                    { "_name": "Studio Display", "_spdisplays_display-serial-number": "SD-1" }
                ]
            }]
        });

        let scan = parse_displays(&value);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].id, "SD-1");
        assert_eq!(scan.devices[0].name, "Studio Display");
        assert_eq!(scan.devices[0].kind, "display");
        assert_eq!(scan.devices[0].connection.kind, "usb");
        assert_eq!(scan.devices[0].connection.confidence, "medium");
        assert_eq!(scan.hidden_device_count, 1);
    }

    #[test]
    fn merge_deduplicates_same_bluetooth_device() {
        let value = bluetooth_payload(json!([
            { "MX Master 3": { "device_address": "aa-bb-cc-dd", "device_minorType": "mouse" } },
            { "_name": "MX Master 3", "device_address": "aa-bb-cc-dd", "device_manufacturer": "Logitech" }
        ]));

        let scan = PeripheralScan::merge(vec![parse_bluetooth(&value)]);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].vendor.as_deref(), Some("Logitech"));
    }

    #[test]
    fn kind_classification() {
        assert_eq!(kind_of("MX Master 3"), "other");
        assert_eq!(kind_of("Wireless Mouse"), "mouse");
        assert_eq!(kind_of("Magic Keyboard"), "keyboard");
        assert_eq!(kind_of("AirPods Pro"), "headset");
        assert_eq!(kind_of("Studio Display"), "display");
        assert_eq!(kind_of("USB Speaker"), "speaker");
        assert_eq!(kind_of("Gamepad"), "gamepad");
    }
}
