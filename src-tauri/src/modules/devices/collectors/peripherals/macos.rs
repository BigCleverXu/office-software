//! macOS 外设采集：解析 `system_profiler` 的蓝牙、USB 与显示器数据。
//!
//! USB 设备同时来自 `system_profiler` 与 IORegistry 的 `IOHIDDevice`：后者可补齐
//! 经拓展坞接入、在「系统报告 → USB」中不可见的键鼠。
//!
//! 解析函数与指令执行分离，便于用固定 fixture 做单元测试。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::models::now_ms;
use crate::modules::devices::model::{BatteryInfo, ConnectionInfo, PeripheralInfo};

use super::super::run_command;
use super::super::Section;
use super::bluetooth;
use super::PeripheralScan;

const HIDDEN_KEYWORDS: [&str; 8] = [
    "internal", "trackpad", "ibridge", "hub", "bus", "bridge", "root", "virtual",
];

const BATTERY_KEYS: [&str; 7] = [
    "device_batteryLevelMain",
    "device_batteryLevelSingle",
    "device_batteryLevel",
    "device_batteryPercent",
    "device_batteryLevelLeft",
    "device_batteryLevelRight",
    "device_batteryLevelCase",
];

/// `system_profiler` 中非设备列表的顶层键：未连接设备与控制器信息不应被当作外设。
const SKIPPED_BLUETOOTH_KEYS: [&str; 2] = ["device_not_connected", "controller_properties"];

pub fn collect() -> Section<PeripheralScan> {
    let mut warnings = Vec::new();
    let mut scans = Vec::new();
    let mut succeeded = 0;

    // 蓝牙有 system_profiler 与 ioreg 两个数据源：任一成功即作为蓝牙来源成功，
    // 再按地址合并（IOKit 优先），避免同一设备出现多张卡片。
    let profiler_bluetooth = match load("SPBluetoothDataType", "蓝牙设备") {
        Ok(value) => {
            succeeded += 1;
            Some(parse_bluetooth(&value))
        }
        Err(warning) => {
            warnings.push(warning);
            None
        }
    };
    let iokit_bluetooth = match load_iokit_hid() {
        Ok(scan) => {
            succeeded += 1;
            Some(scan)
        }
        Err(warning) => {
            warnings.push(warning);
            None
        }
    };
    // `pmset -g accps` 提供与系统设置同源的配件电量，作为 IOKit / system_profiler 的补充。
    let mut bluetooth_scan = merge_bluetooth_scans(iokit_bluetooth, profiler_bluetooth);
    // IOBluetooth 私有属性可覆盖蓝牙音频设备（如耳机），pmset 无法列出这类设备。
    match load_iobluetooth_batteries() {
        Ok(readings) => {
            if !readings.is_empty() {
                let scan = bluetooth_scan.get_or_insert_with(PeripheralScan::default);
                apply_iobluetooth_batteries(scan, &readings, now_ms());
            }
            // 命令可用即视为蓝牙数据源成功，即使当前没有已连接设备。
            succeeded += 1;
        }
        Err(warning) => warnings.push(warning),
    }
    // pmset 最后应用，确保与系统设置同源的配件电量优先覆盖。
    match load_pmset_accps() {
        Ok(accessories) => {
            if !accessories.is_empty() {
                let scan = bluetooth_scan.get_or_insert_with(PeripheralScan::default);
                apply_accessory_batteries(scan, &accessories, now_ms());
            }
            // 命令可用即视为蓝牙数据源成功，即使当前没有配件记录。
            succeeded += 1;
        }
        Err(warning) => warnings.push(warning),
    }
    if let Some(scan) = bluetooth_scan {
        scans.push(scan);
    }

    let profiler_usb = match load("SPUSBDataType", "USB 设备") {
        Ok(value) => {
            succeeded += 1;
            Some(parse_usb(&value))
        }
        Err(warning) => {
            warnings.push(warning);
            None
        }
    };
    let iokit_usb = match load_iokit_usb_hid() {
        Ok(scan) => {
            succeeded += 1;
            Some(scan)
        }
        Err(warning) => {
            warnings.push(warning);
            None
        }
    };
    // `system_profiler` 在部分机型上会返回空的 USB 列表（尤其是拓展坞后的键鼠），
    // IORegistry 的 `IOHIDDevice` 仍能枚举到这些设备；两者按稳定标识合并。
    let usb_scans: Vec<PeripheralScan> = profiler_usb.into_iter().chain(iokit_usb).collect();
    if !usb_scans.is_empty() {
        scans.push(PeripheralScan::merge(usb_scans));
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

/// 合并 IOKit 与 `system_profiler` 的蓝牙结果；两者都失败时返回 `None`。
fn merge_bluetooth_scans(
    iokit: Option<PeripheralScan>,
    system_profiler: Option<PeripheralScan>,
) -> Option<PeripheralScan> {
    if iokit.is_none() && system_profiler.is_none() {
        return None;
    }

    let mut hidden_device_count = 0;
    let mut devices = Vec::new();
    // IOKit 放在前面作为基础记录，电量与名称合并时优先。
    if let Some(scan) = iokit {
        hidden_device_count += scan.hidden_device_count;
        devices.extend(scan.devices);
    }
    if let Some(scan) = system_profiler {
        hidden_device_count += scan.hidden_device_count;
        devices.extend(scan.devices);
    }

    Some(PeripheralScan {
        devices: bluetooth::merge_devices(devices),
        hidden_device_count,
    })
}

// ---------------------------------------------------------------- 配件电量（pmset）

/// `pmset -g accps` 中一条配件电量记录。
#[derive(Debug, Clone, PartialEq)]
pub struct AccessoryBattery {
    pub name: String,
    pub percent: f64,
    pub charging: bool,
}

/// 解析 `pmset -g accps` 输出中的配件电量行。
///
/// 只处理以 `-` 开头的设备行，排除内置电池；同名配件保留最低的非零百分比。
pub fn parse_pmset_accps(text: &str) -> Vec<AccessoryBattery> {
    let mut accessories: Vec<AccessoryBattery> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();

    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix('-') else {
            continue;
        };
        let Some(id_index) = rest.find(" (id=") else {
            continue;
        };
        let name = rest[..id_index].trim();
        if name.is_empty() {
            continue;
        }
        let key = name.to_lowercase();
        if key.contains("internalbattery") || key.contains("internal battery") {
            continue;
        }

        let Some(close_offset) = rest[id_index..].find(')') else {
            continue;
        };
        let after_close = &rest[id_index + close_offset + 1..];
        let Some(percent_end) = after_close.find('%') else {
            continue;
        };
        let Ok(percent) = after_close[..percent_end].trim().parse::<u32>() else {
            continue;
        };
        if !(1..=100).contains(&percent) {
            continue;
        }

        let lower = trimmed.to_lowercase();
        // `discharging` 本身包含 `charging`，需先判否。
        let charging = if lower.contains("discharging") {
            false
        } else {
            lower.contains("charging")
        };
        let percent = percent as f64;

        match positions.get(&key) {
            Some(&index) => {
                if percent < accessories[index].percent {
                    accessories[index].percent = percent;
                    accessories[index].charging = charging;
                }
            }
            None => {
                positions.insert(key, accessories.len());
                accessories.push(AccessoryBattery {
                    name: name.to_string(),
                    percent,
                    charging,
                });
            }
        }
    }

    accessories
}

fn load_pmset_accps() -> Result<Vec<AccessoryBattery>, String> {
    let text = run_command("pmset", &["-g", "accps"])
        .map_err(|error| format!("读取配件电量失败：{error}"))?;
    Ok(parse_pmset_accps(&text))
}

/// 把配件电量写入蓝牙设备；未命中的配件作为新设备补充。
fn apply_accessory_batteries(
    scan: &mut PeripheralScan,
    accessories: &[AccessoryBattery],
    now: i64,
) {
    if accessories.is_empty() {
        return;
    }

    let mut matched: HashSet<String> = HashSet::new();
    for device in scan.devices.iter_mut() {
        if device.connection.kind != "bluetooth" {
            continue;
        }
        let key = device.name.trim().to_lowercase();
        let Some(accessory) = accessories
            .iter()
            .find(|accessory| accessory.name.trim().to_lowercase() == key)
        else {
            continue;
        };

        device.battery = Some(BatteryInfo {
            percent: Some(accessory.percent),
            charging: accessory.charging,
            source: bluetooth::SOURCE_PMSET_ACCPS.to_string(),
            updated_at: Some(now),
            stale: false,
        });
        device.connected = true;
        if device.kind == "other" {
            device.kind = kind_of(&device.name).to_string();
        }
        matched.insert(key);
    }

    for accessory in accessories {
        let key = accessory.name.trim().to_lowercase();
        if matched.contains(&key) {
            continue;
        }
        scan.devices.push(PeripheralInfo {
            id: format!("pmset:{key}"),
            name: accessory.name.clone(),
            kind: kind_of(&accessory.name).to_string(),
            connection: bluetooth::bluetooth_connection(),
            vendor: None,
            model: None,
            serial: None,
            connected: true,
            battery: Some(BatteryInfo {
                percent: Some(accessory.percent),
                charging: accessory.charging,
                source: bluetooth::SOURCE_PMSET_ACCPS.to_string(),
                updated_at: Some(now),
                stale: false,
            }),
        });
    }
}

// ---------------------------------------------------------------- IOBluetooth 电量

/// 固定脚本：通过 JXA 读取已连接蓝牙设备的电量属性，不接收任何用户输入。
const IOBLUETOOTH_SCRIPT: &str = r#"ObjC.import('IOBluetooth');
var devs = $.IOBluetoothDevice.pairedDevices;
var out = [];
for (var i = 0; i < devs.count; i++) {
  var d = devs.objectAtIndex(i);
  if (!d.isConnected) continue;
  var rec = { name: d.name.js, address: d.addressString.js };
  var fields = ['batteryPercentSingle','batteryPercentCombined','batteryPercentLeft','batteryPercentRight','batteryPercentCase'];
  for (var j = 0; j < fields.length; j++) {
    var f = fields[j];
    try { var v = d.valueForKey(f); if (v) rec[f] = Number(v.js) || 0; } catch (e) {}
  }
  out.push(rec);
}
JSON.stringify(out);"#;

/// 20 秒进程内缓存，避免频繁启动 `osascript`。
const IOBLUETOOTH_CACHE_TTL: Duration = Duration::from_secs(20);
static IOBLUETOOTH_CACHE: Mutex<Option<(Instant, Vec<IobluetoothReading>)>> = Mutex::new(None);

/// 单台蓝牙设备的 IOBluetooth 电量字段；电池字段缺失时按 `None` 处理。
#[derive(Debug, Clone, Deserialize)]
pub struct IobluetoothReading {
    #[serde(default)]
    name: String,
    #[serde(default)]
    address: String,
    #[serde(rename = "batteryPercentSingle", default)]
    single: Option<u16>,
    #[serde(rename = "batteryPercentCombined", default)]
    combined: Option<u16>,
    #[serde(rename = "batteryPercentLeft", default)]
    left: Option<u16>,
    #[serde(rename = "batteryPercentRight", default)]
    right: Option<u16>,
    #[serde(rename = "batteryPercentCase", default)]
    #[allow(dead_code)]
    case: Option<u16>,
}

/// 解析 JXA 输出的 JSON 数组；解析失败返回空，过滤名称或地址为空的记录。
pub fn parse_iobluetooth_readings(text: &str) -> Vec<IobluetoothReading> {
    let readings: Vec<IobluetoothReading> = serde_json::from_str(text).unwrap_or_default();
    readings
        .into_iter()
        .filter(|reading| !reading.name.trim().is_empty() && !reading.address.trim().is_empty())
        .collect()
}

/// 电量优先级：single > combined > min(left, right)；忽略 0 与越界值。
fn iobluetooth_percent(reading: &IobluetoothReading) -> Option<f64> {
    let valid = |value: Option<u16>| -> Option<f64> {
        value
            .filter(|percent| (1..=100).contains(percent))
            .map(f64::from)
    };

    if let Some(percent) = valid(reading.single) {
        return Some(percent);
    }
    if let Some(percent) = valid(reading.combined) {
        return Some(percent);
    }
    match (valid(reading.left), valid(reading.right)) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    }
}

fn iobluetooth_battery(percent: f64, now: i64) -> BatteryInfo {
    BatteryInfo {
        percent: Some(percent),
        charging: false,
        source: bluetooth::SOURCE_IOBLUETOOTH.to_string(),
        updated_at: Some(now),
        stale: false,
    }
}

fn load_iobluetooth_batteries() -> Result<Vec<IobluetoothReading>, String> {
    if let Ok(cache) = IOBLUETOOTH_CACHE.lock() {
        if let Some((at, readings)) = cache.as_ref() {
            if at.elapsed() < IOBLUETOOTH_CACHE_TTL {
                return Ok(readings.clone());
            }
        }
    }

    let text = run_command("osascript", &["-l", "JavaScript", "-e", IOBLUETOOTH_SCRIPT])
        .map_err(|error| format!("读取蓝牙音频设备电量失败：{error}"))?;
    let readings = parse_iobluetooth_readings(&text);

    if let Ok(mut cache) = IOBLUETOOTH_CACHE.lock() {
        *cache = Some((Instant::now(), readings.clone()));
    }
    Ok(readings)
}

/// 把 IOBluetooth 电量写入蓝牙设备；先按地址、再按名称匹配，未命中则新增。
fn apply_iobluetooth_batteries(
    scan: &mut PeripheralScan,
    readings: &[IobluetoothReading],
    now: i64,
) {
    for reading in readings {
        let Some(percent) = iobluetooth_percent(reading) else {
            continue;
        };
        let address = bluetooth::normalize_address(&reading.address);
        let name_key = reading.name.trim().to_lowercase();

        let by_address = address.as_ref().and_then(|address| {
            scan.devices.iter().position(|device| {
                device.connection.kind == "bluetooth"
                    && (bluetooth::normalize_address(&device.id).as_deref()
                        == Some(address.as_str())
                        || device
                            .serial
                            .as_deref()
                            .and_then(bluetooth::normalize_address)
                            .as_deref()
                            == Some(address.as_str()))
            })
        });
        let position = by_address.or_else(|| {
            scan.devices.iter().position(|device| {
                device.connection.kind == "bluetooth"
                    && device.name.trim().to_lowercase() == name_key
            })
        });

        if let Some(position) = position {
            let device = &mut scan.devices[position];
            device.battery = Some(iobluetooth_battery(percent, now));
            device.connected = true;
            if device.kind == "other" {
                device.kind = kind_of(&device.name).to_string();
            }
            continue;
        }

        let id = address
            .clone()
            .unwrap_or_else(|| format!("iobluetooth:{name_key}"));
        scan.devices.push(PeripheralInfo {
            id,
            name: reading.name.trim().to_string(),
            kind: kind_of(&reading.name).to_string(),
            connection: bluetooth::bluetooth_connection(),
            vendor: None,
            model: None,
            serial: None,
            connected: true,
            battery: Some(iobluetooth_battery(percent, now)),
        });
    }
}

fn load_iokit_hid() -> Result<PeripheralScan, String> {
    let text = run_command(
        "ioreg",
        &["-r", "-c", "AppleDeviceManagementHIDEventService", "-l"],
    )
    .map_err(|error| format!("读取蓝牙 HID 设备失败：{error}"))?;
    Ok(parse_iokit_hid(&text))
}

fn load_iokit_usb_hid() -> Result<PeripheralScan, String> {
    let text = run_command("ioreg", &["-r", "-c", "IOHIDDevice", "-l"])
        .map_err(|error| format!("读取 USB HID 设备失败：{error}"))?;
    Ok(parse_iokit_usb_hid(&text))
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
                    // 未连接设备与控制器信息不属于已连接外设清单。
                    if SKIPPED_BLUETOOTH_KEYS.contains(&key.as_str()) {
                        continue;
                    }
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
        connection: bluetooth::bluetooth_connection(),
        vendor: text_of(map.get("device_manufacturer")),
        model: text_of(map.get("device_model")),
        serial,
        connected: true,
        battery: bluetooth_battery(map),
    })
}

fn bluetooth_battery(map: &Map<String, Value>) -> Option<BatteryInfo> {
    if let Some(battery) = battery_from_keys(map) {
        return Some(battery);
    }

    // 部分系统版本把电量放在嵌套的 `device_batteryData` 对象（或对象数组）里。
    match map.get("device_batteryData") {
        Some(Value::Object(data)) => battery_from_keys(data),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_object)
            .find_map(battery_from_keys),
        _ => None,
    }
}

fn battery_from_keys(map: &Map<String, Value>) -> Option<BatteryInfo> {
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
        source: bluetooth::SOURCE_SYSTEM_PROFILER.to_string(),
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

// ---------------------------------------------------------------- IOKit HID

/// `ioreg` 中一个键值对的值。
#[derive(Debug, Clone)]
enum IoregValue {
    Text(String),
    Number(i64),
}

/// 解析 `ioreg -r -c AppleDeviceManagementHIDEventService -l` 的输出。
///
/// 每个以 `+-o ` 开头的节点是一台设备；只保留蓝牙传输、带电池且电量与地址有效的
/// 记录，IOKit 之外的信息（如厂商）由 system_profiler 合并补齐。
pub fn parse_iokit_hid(text: &str) -> PeripheralScan {
    let mut scan = PeripheralScan::default();
    for block in ioreg_blocks(text) {
        if let Some(device) = iokit_device(&block) {
            scan.devices.push(device);
        }
    }
    scan
}

/// 把 `ioreg` 输出按节点切块：每个 `+-o ` 开头的节点对应一组属性。
fn ioreg_blocks(text: &str) -> Vec<Vec<(String, IoregValue)>> {
    let mut blocks: Vec<Vec<(String, IoregValue)>> = Vec::new();
    let mut current: Option<Vec<(String, IoregValue)>> = None;

    for line in text.lines() {
        let trimmed = strip_tree_prefix(line);
        if trimmed.starts_with("+-o ") {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            current = Some(Vec::new());
            continue;
        }
        if let Some(block) = current.as_mut() {
            if let Some(entry) = parse_ioreg_line(line) {
                block.push(entry);
            }
        }
    }
    if let Some(block) = current.take() {
        blocks.push(block);
    }

    blocks
}

/// 去掉 ioreg 树形输出的缩进与 `|` 前缀。
fn strip_tree_prefix(line: &str) -> &str {
    line.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '|')
}

/// 解析 `"Key" = "Value"` 或 `"Key" = 123`，忽略数组、字典等嵌套结构。
fn parse_ioreg_line(line: &str) -> Option<(String, IoregValue)> {
    let line = strip_tree_prefix(line).trim();
    let rest = line.strip_prefix('"')?;
    let (key, rest) = rest.split_once('"')?;
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    if rest.starts_with('(') || rest.starts_with('{') || rest.starts_with('<') {
        return None;
    }

    if let Some(inner) = rest.strip_prefix('"') {
        let end = inner.find('"')?;
        return Some((key.to_string(), IoregValue::Text(inner[..end].to_string())));
    }

    let token = rest
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .next()?;
    let number = token.parse::<i64>().ok()?;
    Some((key.to_string(), IoregValue::Number(number)))
}

fn iokit_device(block: &[(String, IoregValue)]) -> Option<PeripheralInfo> {
    let text = |key: &str| {
        block
            .iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, value)| match value {
                IoregValue::Text(text) => Some(text.as_str()),
                IoregValue::Number(_) => None,
            })
    };
    let number = |key: &str| {
        block
            .iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, value)| match value {
                IoregValue::Number(number) => Some(*number),
                IoregValue::Text(text) => text.trim().parse::<i64>().ok(),
            })
    };

    let transport = text("Transport")?;
    if !transport.to_lowercase().contains("bluetooth") {
        return None;
    }
    if let Some(flag) = text("HasBattery") {
        let lower = flag.trim().to_lowercase();
        if lower == "0" || lower == "false" || lower == "no" {
            return None;
        }
    } else if number("HasBattery") == Some(0) {
        return None;
    }

    let percent = bluetooth::valid_percent(number("BatteryPercent")? as f64)?;
    let address = bluetooth::normalize_address(text("DeviceAddress")?)?;
    let name = text("Product")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(address.as_str())
        .to_string();
    let charging = number("BatteryStatusFlags").unwrap_or(0) & 0x2 != 0;

    Some(PeripheralInfo {
        id: address,
        kind: kind_of(&name).to_string(),
        name,
        connection: bluetooth::bluetooth_connection(),
        vendor: None,
        model: None,
        serial: None,
        connected: true,
        battery: Some(bluetooth::battery_info(
            Some(percent),
            charging,
            bluetooth::SOURCE_IOKIT,
            now_ms(),
        )),
    })
}

// ---------------------------------------------------------------- USB HID（IORegistry）

/// 单个 `IOHIDDevice` 节点中与物理 USB 设备相关的字段。
struct UsbHidEntry {
    key: String,
    product: Option<String>,
    manufacturer: Option<String>,
    serial: Option<String>,
    vendor_id: i64,
    product_id: i64,
    kind: &'static str,
}

/// 解析 `ioreg -r -c IOHIDDevice -l` 输出，把同一物理设备的多个 HID 接口合并为一张卡。
///
/// 同一键盘/鼠标会暴露键盘、厂商自定义、鼠标等多个 `IOHIDDevice` 节点，它们的
/// VendorID / ProductID / LocationID / Product 相同，因此按稳定聚合键去重。
pub fn parse_iokit_usb_hid(text: &str) -> PeripheralScan {
    let mut scan = PeripheralScan::default();
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<UsbHidEntry>> = HashMap::new();

    for block in ioreg_blocks(text) {
        let Some(entry) = usb_hid_entry(&block) else {
            continue;
        };
        let key = entry.key.clone();
        match groups.get_mut(&key) {
            Some(entries) => entries.push(entry),
            None => {
                order.push(key.clone());
                groups.insert(key, vec![entry]);
            }
        }
    }

    for key in order {
        if let Some(entries) = groups.remove(&key) {
            if let Some(device) = usb_hid_device(&key, &entries) {
                scan.devices.push(device);
            }
        }
    }

    scan
}

/// 解析一个 `IOHIDDevice` 节点；非 USB 传输或缺少 VID/PID 时返回 `None`。
fn usb_hid_entry(block: &[(String, IoregValue)]) -> Option<UsbHidEntry> {
    let text = |key: &str| {
        block
            .iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, value)| match value {
                IoregValue::Text(text) => Some(text.as_str()),
                IoregValue::Number(_) => None,
            })
    };
    let number = |key: &str| {
        block
            .iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, value)| match value {
                IoregValue::Number(number) => Some(*number),
                IoregValue::Text(text) => text.trim().parse::<i64>().ok(),
            })
    };
    let cleaned = |key: &str| {
        text(key)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };

    // 只接受 USB 传输：SPMI / Audio / SPU / Bluetooth 等内置或无线设备全部跳过。
    if !text("Transport")?.trim().eq_ignore_ascii_case("USB") {
        return None;
    }

    let vendor_id = number("VendorID").unwrap_or(0);
    let product_id = number("ProductID").unwrap_or(0);
    // 两者都为 0 通常是内置 HID 噪声，无法稳定聚合。
    if vendor_id == 0 && product_id == 0 {
        return None;
    }

    let product = cleaned("Product");
    let manufacturer = cleaned("Manufacturer");
    let serial = cleaned("SerialNumber");
    let location_id = number("LocationID").unwrap_or(0);
    let key = serial
        .clone()
        .unwrap_or_else(|| format!("hid:{vendor_id:04X}:{product_id:04X}:{location_id}"));

    let name_kind = product.as_deref().map(kind_of).unwrap_or("other");
    let kind = if name_kind == "other" {
        usage_kind(number("PrimaryUsagePage"), number("PrimaryUsage"))
    } else {
        name_kind
    };

    Some(UsbHidEntry {
        key,
        product,
        manufacturer,
        serial,
        vendor_id,
        product_id,
        kind,
    })
}

/// 按 HID usage 推断类别：键盘 0x01/0x06、鼠标 0x01/0x02、手柄 0x01/0x05。
fn usage_kind(page: Option<i64>, usage: Option<i64>) -> &'static str {
    match (page, usage) {
        (Some(0x01), Some(0x06)) => "keyboard",
        (Some(0x01), Some(0x02)) => "mouse",
        (Some(0x01), Some(0x05)) => "gamepad",
        _ => "other",
    }
}

/// 把一个聚合键下的多个接口记录合并成一台设备。
fn usb_hid_device(key: &str, entries: &[UsbHidEntry]) -> Option<PeripheralInfo> {
    let first = entries.first()?;
    let product = entries.iter().find_map(|entry| entry.product.as_deref());
    let manufacturer = entries
        .iter()
        .find_map(|entry| entry.manufacturer.as_deref());
    let serial = entries.iter().find_map(|entry| entry.serial.as_deref());

    let name = product
        .map(str::to_string)
        .or_else(|| manufacturer.map(str::to_string))
        .unwrap_or_else(|| {
            format!(
                "USB HID 设备 {:04X}:{:04X}",
                first.vendor_id, first.product_id
            )
        });

    // 名称分类优先；名称无法识别时使用 HID usage，先出现的明确类别保留。
    let kind = entries
        .iter()
        .map(|entry| entry.kind)
        .find(|kind| *kind != "other")
        .unwrap_or("other");

    Some(PeripheralInfo {
        id: key.to_string(),
        name,
        kind: kind.to_string(),
        connection: ConnectionInfo {
            kind: "usb".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        },
        vendor: manufacturer.map(str::to_string),
        model: (first.product_id > 0).then(|| format!("0x{:04X}", first.product_id)),
        serial: serial.map(str::to_string),
        connected: true,
        battery: None,
    })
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
    let vendor_id = text_of(map.get("vendor_id"));
    let product_id = text_of(map.get("product_id"));

    let id = serial
        .clone()
        .or_else(|| {
            let vendor = vendor_id.as_deref().and_then(first_token)?;
            let product = product_id.as_deref().and_then(first_token)?;
            Some(format!("{vendor}:{product}"))
        })
        .unwrap_or_else(|| name.to_string());

    let vendor = text_of(map.get("manufacturer"))
        .or_else(|| vendor_id.as_deref().and_then(vendor_name_from_field));

    PeripheralInfo {
        id,
        name: name.to_string(),
        kind: kind_of(name).to_string(),
        connection: ConnectionInfo {
            kind: "usb".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        },
        vendor,
        model: product_id,
        serial,
        connected: true,
        battery: None,
    }
}

/// 取字段第一个空白分隔的 token，例如 `0x05ac  (Apple Inc.)` → `0x05ac`。
fn first_token(value: &str) -> Option<String> {
    value
        .split_whitespace()
        .next()
        .map(str::to_string)
        .filter(|token| !token.is_empty())
}

/// 从 `vendor_id` 中提取可展示的厂商名，优先括号内的文本。
fn vendor_name_from_field(field: &str) -> Option<String> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(start) = trimmed.find('(') {
        let inner = &trimmed[start + 1..];
        let inner = inner.split(')').next().unwrap_or(inner).trim();
        if !inner.is_empty() {
            return Some(inner.to_string());
        }
    }
    Some(trimmed.to_string())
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
        || lower.contains("buds")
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
    fn bluetooth_ignores_not_connected_and_controller_properties() {
        let value = json!({
            "SPBluetoothDataType": [{
                "controller_properties": { "controller_chipset": "BCM_4388C2" },
                "device_connected": [{
                    "_name": "Magic Keyboard",
                    "device_address": "aa-bb-cc-dd-ee-ff",
                    "device_batteryLevelMain": 88
                }],
                "device_not_connected": [{
                    "_name": "Old Mouse",
                    "device_address": "11-22-33-44-55-66",
                    "device_batteryLevel": 50
                }]
            }]
        });

        let scan = parse_bluetooth(&value);
        assert_eq!(
            scan.devices
                .iter()
                .map(|device| device.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Magic Keyboard"]
        );
        assert_eq!(
            scan.devices[0]
                .battery
                .as_ref()
                .and_then(|battery| battery.percent),
            Some(88.0)
        );
    }

    #[test]
    fn bluetooth_reads_main_single_and_nested_battery_data() {
        let value = bluetooth_payload(json!([
            { "_name": "Main", "device_batteryLevelMain": 77 },
            { "_name": "Single", "device_batteryLevelSingle": "66%" },
            { "_name": "Nested", "device_batteryData": { "device_batteryLevelMain": "55%" } }
        ]));

        let scan = parse_bluetooth(&value);
        let percent = |index: usize| {
            scan.devices[index]
                .battery
                .as_ref()
                .and_then(|battery| battery.percent)
        };
        assert_eq!(percent(0), Some(77.0));
        assert_eq!(percent(1), Some(66.0));
        assert_eq!(percent(2), Some(55.0));
    }

    const IOKIT_FIXTURE: &str = r#"
+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService, id 0x100000abc, registered, matched, active, busy 0 (0 ms), retain 9>
    {
      "Product" = "Magic Keyboard"
      "Transport" = "Bluetooth"
      "DeviceAddress" = "AA-BB-CC-DD-EE-FF"
      "BatteryPercent" = 85
      "BatteryStatusFlags" = 2
      "HasBattery" = 1
    }
+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService, id 0x100000abd, registered, matched, active, busy 0 (0 ms), retain 9>
    {
      "Product" = "USB Keyboard"
      "Transport" = "USB"
      "DeviceAddress" = "11-22-33-44-55-66"
      "BatteryPercent" = 50
      "HasBattery" = 1
    }
+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService, id 0x100000abe, registered, matched, active, busy 0 (0 ms), retain 9>
    {
      "Product" = "Wireless Mouse"
      "Transport" = "Bluetooth"
      "DeviceAddress" = "11-22-33-44-55-77"
      "BatteryPercent" = 80
      "HasBattery" = 0
    }
"#;

    #[test]
    fn iokit_parses_bluetooth_hid_and_skips_usb_or_batteryless() {
        let scan = parse_iokit_hid(IOKIT_FIXTURE);

        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "AABBCCDDEEFF");
        assert_eq!(device.name, "Magic Keyboard");
        assert_eq!(device.kind, "keyboard");
        assert_eq!(device.connection.kind, "bluetooth");
        assert_eq!(device.connection.evidence, "system");
        assert_eq!(device.connection.confidence, "high");
        assert!(device.connected);
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(85.0));
        assert!(battery.charging);
        assert_eq!(battery.source, "iokit");
        assert!(!battery.stale);
    }

    #[test]
    fn iokit_and_system_profiler_merge_by_address_with_iokit_battery() {
        let profiler = parse_bluetooth(&bluetooth_payload(json!([{
            "Magic Keyboard": {
                "device_address": "aa-bb-cc-dd-ee-ff",
                "device_minorType": "keyboard",
                "device_batteryLevelMain": 60
            }
        }])));
        let iokit = parse_iokit_hid(IOKIT_FIXTURE);

        let merged = merge_bluetooth_scans(Some(iokit), Some(profiler)).expect("merged");
        assert_eq!(merged.devices.len(), 1);
        let device = &merged.devices[0];
        assert_eq!(device.id, "AABBCCDDEEFF");
        assert_eq!(device.name, "Magic Keyboard");
        assert_eq!(device.kind, "keyboard");
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(85.0));
        assert_eq!(battery.source, "iokit");
    }

    #[test]
    fn merge_bluetooth_scans_returns_none_when_both_sources_missing() {
        assert!(merge_bluetooth_scans(None, None).is_none());
    }

    #[test]
    fn kind_classification() {
        assert_eq!(kind_of("MX Master 3"), "other");
        assert_eq!(kind_of("Wireless Mouse"), "mouse");
        assert_eq!(kind_of("Magic Keyboard"), "keyboard");
        assert_eq!(kind_of("AirPods Pro"), "headset");
        assert_eq!(kind_of("HUAWEI FreeBuds Pro"), "headset");
        assert_eq!(kind_of("Galaxy Buds"), "headset");
        assert_eq!(kind_of("Studio Display"), "display");
        assert_eq!(kind_of("USB Speaker"), "speaker");
        assert_eq!(kind_of("Gamepad"), "gamepad");
    }

    // ------------------------------------------------------------ 配件电量

    fn accessory(name: &str, percent: f64, charging: bool) -> AccessoryBattery {
        AccessoryBattery {
            name: name.to_string(),
            percent,
            charging,
        }
    }

    fn bluetooth_device(name: &str, kind: &str, battery: Option<BatteryInfo>) -> PeripheralInfo {
        PeripheralInfo {
            id: format!("bt:{name}"),
            name: name.to_string(),
            kind: kind.to_string(),
            connection: bluetooth::bluetooth_connection(),
            connected: true,
            battery,
            ..PeripheralInfo::default()
        }
    }

    #[test]
    fn pmset_accps_parses_accessory_batteries() {
        let text = concat!(
            "Now drawing from 'AC Power'\n",
            " -Keychron K3 Max (id=1333924746)\t99%;\n",
            " -HUAWEI FreeBuds Pro (id=2061439233)\t80%;\n",
        );
        let accessories = parse_pmset_accps(text);
        assert_eq!(accessories.len(), 2);
        assert_eq!(accessories[0], accessory("Keychron K3 Max", 99.0, false));
        assert_eq!(
            accessories[1],
            accessory("HUAWEI FreeBuds Pro", 80.0, false)
        );
    }

    #[test]
    fn pmset_accps_skips_internal_and_invalid_percentages() {
        let text = concat!(
            " -InternalBattery-0 (id=4653059)\t100%;\n",
            " -internal battery (id=42)\t55%;\n",
            " -Empty Battery (id=1)\t0%;\n",
            " -Over Battery (id=2)\t101%;\n",
            " -Valid (id=3)\t75%;\n",
        );
        let accessories = parse_pmset_accps(text);
        assert_eq!(accessories, vec![accessory("Valid", 75.0, false)]);
    }

    #[test]
    fn pmset_accps_detects_charging_and_discharging() {
        let text = concat!(
            " -Keychron K3 Max (id=1)\t99%; charging present: true\n",
            " -Wireless Mouse (id=2)\t50%; discharging present: true\n",
            " -Plain (id=3)\t40%;\n",
        );
        let accessories = parse_pmset_accps(text);
        let find = |name: &str| {
            accessories
                .iter()
                .find(|accessory| accessory.name == name)
                .expect("accessory")
        };
        assert!(find("Keychron K3 Max").charging);
        assert!(!find("Wireless Mouse").charging);
        assert!(!find("Plain").charging);
    }

    #[test]
    fn pmset_accps_deduplicates_name_by_lowest_percent() {
        let text = concat!(
            " -Keychron K3 Max (id=1)\t99%;\n",
            " -Keychron K3 Max (id=2)\t80%; charging present: true\n",
        );
        let accessories = parse_pmset_accps(text);
        assert_eq!(accessories.len(), 1);
        assert_eq!(accessories[0], accessory("Keychron K3 Max", 80.0, true));
    }

    #[test]
    fn apply_accessory_batteries_updates_matching_bluetooth_devices() {
        let stale = BatteryInfo {
            percent: Some(100.0),
            charging: false,
            source: bluetooth::SOURCE_SYSTEM_PROFILER.to_string(),
            updated_at: Some(1),
            stale: true,
        };
        let mut scan = PeripheralScan {
            devices: vec![
                bluetooth_device("HUAWEI FreeBuds Pro", "other", None),
                bluetooth_device("Keychron K3 Max", "keyboard", Some(stale)),
            ],
            hidden_device_count: 0,
        };
        let accessories = vec![
            accessory("HUAWEI FreeBuds Pro", 80.0, false),
            accessory("Keychron K3 Max", 99.0, false),
        ];

        apply_accessory_batteries(&mut scan, &accessories, 123);

        assert_eq!(scan.devices.len(), 2);

        let huawei = &scan.devices[0];
        assert_eq!(huawei.kind, "headset");
        assert!(huawei.connected);
        let battery = huawei.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(80.0));
        assert!(!battery.charging);
        assert_eq!(battery.source, bluetooth::SOURCE_PMSET_ACCPS);
        assert_eq!(battery.updated_at, Some(123));
        assert!(!battery.stale);

        let keychron = &scan.devices[1];
        let battery = keychron.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(99.0));
        assert_eq!(battery.source, bluetooth::SOURCE_PMSET_ACCPS);
        assert!(!battery.stale);
    }

    #[test]
    fn apply_accessory_batteries_adds_unmatched_accessories() {
        let mut scan = PeripheralScan::default();
        apply_accessory_batteries(&mut scan, &[accessory("Galaxy Buds", 55.0, true)], 9);

        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "pmset:galaxy buds");
        assert_eq!(device.name, "Galaxy Buds");
        assert_eq!(device.kind, "headset");
        assert_eq!(device.connection.kind, "bluetooth");
        assert!(device.connected);
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(55.0));
        assert!(battery.charging);
        assert_eq!(battery.source, bluetooth::SOURCE_PMSET_ACCPS);
    }

    #[test]
    fn apply_accessory_batteries_ignores_non_bluetooth_devices() {
        let mut usb = bluetooth_device("HUAWEI FreeBuds Pro", "other", None);
        usb.id = "usb-1".to_string();
        usb.connection = ConnectionInfo {
            kind: "usb".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        };
        let mut scan = PeripheralScan {
            devices: vec![usb],
            hidden_device_count: 0,
        };

        apply_accessory_batteries(
            &mut scan,
            &[accessory("HUAWEI FreeBuds Pro", 80.0, false)],
            1,
        );

        assert_eq!(scan.devices.len(), 2);
        let usb = &scan.devices[0];
        assert_eq!(usb.connection.kind, "usb");
        assert_eq!(usb.kind, "other");
        assert!(usb.battery.is_none());

        let added = &scan.devices[1];
        assert_eq!(added.connection.kind, "bluetooth");
        assert_eq!(added.battery.as_ref().and_then(|b| b.percent), Some(80.0));
    }

    #[test]
    fn usb_uses_vendor_and_product_ids_for_identity() {
        let value = usb_payload(json!([{
            "_name": "USB Camera",
            "vendor_id": "0x05ac  (Apple Inc.)",
            "product_id": "0x9111",
            "serial_num": ""
        }]));

        let scan = parse_usb(&value);
        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.name, "USB Camera");
        assert_eq!(device.id, "0x05ac:0x9111");
        assert_eq!(device.model.as_deref(), Some("0x9111"));
        assert_eq!(device.vendor.as_deref(), Some("Apple Inc."));
    }

    // ------------------------------------------------------------ IOBluetooth

    fn reading(name: &str, address: &str) -> IobluetoothReading {
        IobluetoothReading {
            name: name.to_string(),
            address: address.to_string(),
            single: None,
            combined: None,
            left: None,
            right: None,
            case: None,
        }
    }

    #[test]
    fn iobluetooth_parses_json_and_picks_best_percent() {
        let text = r#"[
            {"name":"HUAWEI FreeBuds Pro","address":"AA-BB-CC-DD-EE-FF","batteryPercentSingle":80},
            {"name":"Single Zero","address":"11-22-33-44-55-66","batteryPercentSingle":0,"batteryPercentCombined":75},
            {"name":"Bud Left Right","address":"22-33-44-55-66-77","batteryPercentLeft":80,"batteryPercentRight":60},
            {"name":"Over","address":"33-44-55-66-77-88","batteryPercentSingle":101},
            {"name":"Case Only","address":"44-55-66-77-88-99","batteryPercentCase":90},
            {"name":"","address":"55-66-77-88-99-AA","batteryPercentSingle":50},
            {"name":"No Address","address":"","batteryPercentSingle":50}
        ]"#;
        let readings = parse_iobluetooth_readings(text);
        assert_eq!(readings.len(), 5);
        let find = |name: &str| {
            readings
                .iter()
                .find(|reading| reading.name == name)
                .expect("reading")
        };
        assert_eq!(iobluetooth_percent(find("HUAWEI FreeBuds Pro")), Some(80.0));
        assert_eq!(iobluetooth_percent(find("Single Zero")), Some(75.0));
        assert_eq!(iobluetooth_percent(find("Bud Left Right")), Some(60.0));
        assert_eq!(iobluetooth_percent(find("Over")), None);
        assert_eq!(iobluetooth_percent(find("Case Only")), None);
    }

    #[test]
    fn iobluetooth_invalid_json_returns_empty() {
        assert!(parse_iobluetooth_readings("not json").is_empty());
        assert!(parse_iobluetooth_readings("").is_empty());
    }

    #[test]
    fn apply_iobluetooth_updates_matching_device_by_name() {
        let mut scan = PeripheralScan {
            devices: vec![bluetooth_device("HUAWEI FreeBuds Pro", "other", None)],
            hidden_device_count: 0,
        };
        let mut rec = reading("HUAWEI FreeBuds Pro", "AA:BB:CC:DD:EE:FF");
        rec.single = Some(80);

        apply_iobluetooth_batteries(&mut scan, &[rec], 55);

        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.kind, "headset");
        assert!(device.connected);
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(80.0));
        assert!(!battery.charging);
        assert_eq!(battery.source, bluetooth::SOURCE_IOBLUETOOTH);
        assert_eq!(battery.updated_at, Some(55));
        assert!(!battery.stale);
    }

    #[test]
    fn apply_iobluetooth_matches_by_address_before_name() {
        let mut existing = bluetooth_device("Old Name", "other", None);
        existing.id = "AA:BB:CC:DD:EE:FF".to_string();
        let mut scan = PeripheralScan {
            devices: vec![existing],
            hidden_device_count: 0,
        };
        let mut rec = reading("HUAWEI FreeBuds Pro", "aabbccddeeff");
        rec.combined = Some(75);

        apply_iobluetooth_batteries(&mut scan, &[rec], 1);

        assert_eq!(scan.devices.len(), 1);
        let battery = scan.devices[0].battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(75.0));
        assert_eq!(battery.source, bluetooth::SOURCE_IOBLUETOOTH);
    }

    #[test]
    fn apply_iobluetooth_adds_unmatched_device() {
        let mut scan = PeripheralScan::default();
        let mut rec = reading("HUAWEI FreeBuds Pro", "AA-BB-CC-DD-EE-FF");
        rec.single = Some(80);

        apply_iobluetooth_batteries(&mut scan, &[rec], 7);

        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "AABBCCDDEEFF");
        assert_eq!(device.name, "HUAWEI FreeBuds Pro");
        assert_eq!(device.kind, "headset");
        assert_eq!(device.connection.kind, "bluetooth");
        assert_eq!(device.battery.as_ref().and_then(|b| b.percent), Some(80.0));
    }

    #[test]
    fn apply_iobluetooth_falls_back_to_name_id() {
        let mut scan = PeripheralScan::default();
        let mut rec = reading("Galaxy Buds", "");
        rec.single = Some(55);

        apply_iobluetooth_batteries(&mut scan, &[rec], 1);

        assert_eq!(scan.devices[0].id, "iobluetooth:galaxy buds");
    }

    #[test]
    fn apply_iobluetooth_ignores_non_bluetooth_devices() {
        let mut usb = bluetooth_device("HUAWEI FreeBuds Pro", "other", None);
        usb.id = "usb-1".to_string();
        usb.connection = ConnectionInfo {
            kind: "usb".to_string(),
            evidence: "system".to_string(),
            confidence: "high".to_string(),
        };
        let mut scan = PeripheralScan {
            devices: vec![usb],
            hidden_device_count: 0,
        };
        let mut rec = reading("HUAWEI FreeBuds Pro", "AA-BB-CC-DD-EE-FF");
        rec.single = Some(80);

        apply_iobluetooth_batteries(&mut scan, &[rec], 1);

        assert_eq!(scan.devices.len(), 2);
        assert_eq!(scan.devices[0].connection.kind, "usb");
        assert!(scan.devices[0].battery.is_none());
        assert_eq!(scan.devices[1].connection.kind, "bluetooth");
    }

    #[test]
    fn apply_iobluetooth_skips_invalid_or_zero_percent() {
        let mut scan = PeripheralScan::default();
        let mut zero = reading("Zero", "AA-BB-CC-DD-EE-FF");
        zero.single = Some(0);
        zero.combined = Some(0);
        let mut over = reading("Over", "11-22-33-44-55-66");
        over.single = Some(101);

        apply_iobluetooth_batteries(&mut scan, &[zero, over], 1);

        assert!(scan.devices.is_empty());
    }

    // ------------------------------------------------------------ USB HID（IORegistry）

    const IOKIT_USB_HID_FIXTURE: &str = r#"
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x100000a01, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 1
      "VendorID" = 13364
      "Product" = "Keychron K3 Max"
      "Transport" = "USB"
      "Manufacturer" = "Keychron"
      "ProductID" = 2616
      "LocationID" = 17891328
      "PrimaryUsage" = 6
    }
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x100000a02, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 65376
      "VendorID" = 13364
      "Product" = "Keychron K3 Max"
      "Transport" = "USB"
      "Manufacturer" = "Keychron"
      "ProductID" = 2616
      "LocationID" = 17891328
      "PrimaryUsage" = 97
    }
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x100000a03, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 1
      "VendorID" = 13364
      "Product" = "Keychron K3 Max"
      "Transport" = "USB"
      "Manufacturer" = "Keychron"
      "ProductID" = 2616
      "LocationID" = 17891328
      "PrimaryUsage" = 2
    }
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x100000a04, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 65280
      "VendorID" = 21325
      "Transport" = "USB"
      "Manufacturer" = "MACROSILICON"
      "ProductID" = 8457
      "LocationID" = 18022400
      "PrimaryUsage" = 1
    }
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x100000a05, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 65280
      "VendorID" = 21325
      "Product" = "BTM"
      "Transport" = "USB"
      "Manufacturer" = "MACROSILICON"
      "ProductID" = 8457
      "LocationID" = 18022400
      "PrimaryUsage" = 1
    }
+-o AppleUserHIDDevice  <class AppleUserHIDDevice, id 0x100000a06, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 1
      "VendorID" = 1452
      "Product" = "Apple Internal Keyboard / Trackpad"
      "Transport" = "SPMI"
      "Manufacturer" = "Apple Inc."
      "ProductID" = 651
      "LocationID" = 0
      "PrimaryUsage" = 6
    }
+-o AppleUserHIDDevice  <class AppleUserHIDDevice, id 0x100000a07, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 1
      "VendorID" = 0
      "Product" = "Audio Headset"
      "Transport" = "Audio"
      "Manufacturer" = "Apple Inc."
      "ProductID" = 0
      "LocationID" = 0
      "PrimaryUsage" = 2
    }
"#;

    #[test]
    fn iokit_usb_hid_merges_interfaces_per_physical_device() {
        let scan = parse_iokit_usb_hid(IOKIT_USB_HID_FIXTURE);
        assert_eq!(scan.devices.len(), 2);
        assert_eq!(scan.hidden_device_count, 0);

        let keychron = &scan.devices[0];
        assert_eq!(keychron.name, "Keychron K3 Max");
        assert_eq!(keychron.vendor.as_deref(), Some("Keychron"));
        assert_eq!(keychron.model.as_deref(), Some("0x0A38"));
        assert_eq!(keychron.id, "hid:3434:0A38:17891328");
        assert_eq!(keychron.kind, "keyboard");
        assert_eq!(keychron.connection.kind, "usb");
        assert_eq!(keychron.connection.evidence, "system");
        assert_eq!(keychron.connection.confidence, "high");
        assert!(keychron.connected);
        assert!(keychron.battery.is_none());
        assert_eq!(keychron.serial, None);

        let macrosilicon = &scan.devices[1];
        assert_eq!(macrosilicon.name, "BTM");
        assert_eq!(macrosilicon.vendor.as_deref(), Some("MACROSILICON"));
        assert_eq!(macrosilicon.model.as_deref(), Some("0x2109"));
        assert_eq!(macrosilicon.id, "hid:534D:2109:18022400");
        assert_eq!(macrosilicon.kind, "other");

        assert!(scan.devices.iter().all(|device| {
            device.name != "Apple Internal Keyboard / Trackpad" && device.name != "Audio Headset"
        }));
    }

    const IOKIT_USB_HID_RAZER_FIXTURE: &str = r#"
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x100000b01, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 1
      "VendorID" = 5426
      "Product" = "Razer DeathAdder Essential"
      "Transport" = "USB"
      "Manufacturer" = "Razer"
      "ProductID" = 152
      "LocationID" = 18087936
      "PrimaryUsage" = 2
    }
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x100000b02, registered, matched, active, busy 0 (4 ms), retain 6>
    {
      "PrimaryUsagePage" = 1
      "VendorID" = 5426
      "Product" = "Razer DeathAdder Essential"
      "Transport" = "USB"
      "Manufacturer" = "Razer"
      "ProductID" = 152
      "LocationID" = 18087936
      "PrimaryUsage" = 6
    }
"#;

    #[test]
    fn iokit_usb_hid_uses_first_interface_usage_for_kind() {
        let scan = parse_iokit_usb_hid(IOKIT_USB_HID_RAZER_FIXTURE);
        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.name, "Razer DeathAdder Essential");
        assert_eq!(device.id, "hid:1532:0098:18087936");
        assert_eq!(device.kind, "mouse");
        assert_eq!(device.model.as_deref(), Some("0x0098"));
    }

    #[test]
    fn iokit_usb_hid_falls_back_to_generated_name() {
        let text = r#"
+-o AppleUserUSBHostHIDDevice  <class AppleUserUSBHostHIDDevice, id 0x1, registered, matched, active, busy 0 (0 ms), retain 1>
    {
      "PrimaryUsagePage" = 1
      "VendorID" = 4660
      "ProductID" = 22136
      "Transport" = "USB"
      "LocationID" = 7
      "PrimaryUsage" = 1
    }
"#;
        let scan = parse_iokit_usb_hid(text);
        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.name, "USB HID 设备 1234:5678");
        assert_eq!(device.id, "hid:1234:5678:7");
        assert_eq!(device.vendor, None);
        assert_eq!(device.model.as_deref(), Some("0x5678"));
        assert_eq!(device.kind, "other");
    }

    #[test]
    fn usb_merge_keeps_iokit_devices_when_system_profiler_is_empty() {
        let hid_scan = parse_iokit_usb_hid(IOKIT_USB_HID_FIXTURE);
        let empty = parse_usb(&json!({ "SPUSBDataType": [] }));
        assert!(empty.devices.is_empty());

        let merged = PeripheralScan::merge(vec![empty, hid_scan.clone()]);
        assert_eq!(merged.devices.len(), 2);
        assert!(merged
            .devices
            .iter()
            .any(|device| device.name == "Keychron K3 Max"));

        // 同一稳定标识的设备再次出现时合并为一条。
        let duplicate = PeripheralScan {
            devices: vec![hid_scan.devices[0].clone()],
            hidden_device_count: 0,
        };
        let merged = PeripheralScan::merge(vec![hid_scan, duplicate]);
        assert_eq!(merged.devices.len(), 2);
    }
}
