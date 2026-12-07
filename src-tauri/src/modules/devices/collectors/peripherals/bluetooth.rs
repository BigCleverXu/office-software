//! 蓝牙设备地址归一化、去重与电量优先级（跨平台纯函数）。
//!
//! macOS 的 `system_profiler` / IOKit 与 Windows 的 PnP 采集结果都会经过这里统一
//! 地址格式与合并策略，避免同一物理设备出现多张卡片，同时在缺少电量时仍保留设备。
//!
//! 仅按公开的蓝牙地址格式与属性键独立实现，未复制任何第三方项目代码。

// 各平台会用到不同子集：macOS 不使用 Windows 的实例 ID 解析，Windows 不使用 IOKit
// 来源标记。非测试构建统一放行未使用告警，避免引入噪声。
#![cfg_attr(not(test), allow(dead_code))]

use std::collections::HashMap;

use crate::modules::devices::model::{BatteryInfo, ConnectionInfo, PeripheralInfo};

/// 经典蓝牙电量来源。
pub const SOURCE_CLASSIC_BT: &str = "classic_bt";
/// BLE GATT 电量来源。
pub const SOURCE_BLE_GATT: &str = "ble_gatt";
/// macOS `system_profiler` 电量来源。
pub const SOURCE_SYSTEM_PROFILER: &str = "system_profiler";
/// macOS IOKit 电量来源。
pub const SOURCE_IOKIT: &str = "iokit";
/// macOS `pmset -g accps` 配件电量来源。
pub const SOURCE_PMSET_ACCPS: &str = "pmset_accps";
/// macOS IOBluetooth 私有属性电量来源。
pub const SOURCE_IOBLUETOOTH: &str = "iobluetooth";

/// 无法作为展示名称的通用名称（小写比较）。
const GENERIC_NAMES: [&str; 5] = [
    "bluetooth device",
    "wireless device",
    "unknown",
    "hid device",
    "bluetooth",
];

/// 从字符串中提取 12 位十六进制蓝牙地址，统一返回大写、无分隔格式。
///
/// 支持 `aa-bb-cc-dd-ee-ff`、`AA:BB:CC:DD:EE:FF`、`BTHENUM\DEV_AABBCCDDEEFF`
/// 以及带 `&` 后缀等形式。为避免把 `BTHENUM` / `DEV` 前缀里的十六进制字符误认成
/// 地址，先按「非十六进制且非分隔符」切分，再在每段中剔除分隔符后校验长度。
pub fn normalize_address(raw: &str) -> Option<String> {
    for token in raw.split(|ch: char| !(ch.is_ascii_hexdigit() || matches!(ch, '-' | ':' | '.'))) {
        let compact: String = token.chars().filter(|ch| ch.is_ascii_hexdigit()).collect();
        if compact.len() == 12 {
            return Some(compact.to_ascii_uppercase());
        }
    }
    None
}

/// 仅当实例 ID 以 `bthenum\` 或 `bthle\` 开头时提取蓝牙地址。
pub fn address_from_instance_id(instance_id: &str) -> Option<String> {
    let trimmed = instance_id.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("bthenum\\") || lower.starts_with("bthle\\")) {
        return None;
    }
    normalize_address(trimmed)
}

/// 蓝牙音频设备名称里常见的服务后缀（小写比较，长后缀在前，避免部分匹配）。
const NAME_SUFFIXES: [&str; 9] = [
    "avrcp 传输",
    "avrcp transport",
    "avrcp",
    "stereo",
    "hands-free ag audio",
    "hands-free",
    "免提",
    "麦克风",
    "microphone",
];

/// 归一化蓝牙音频设备名称：去掉 AVRCP / Stereo / Hands-Free 等服务后缀。
///
/// Windows 会把同一副耳机枚举成多个名称（如 `xxx Avrcp 传输`、`xxx Hands-Free AG Audio`），
/// 归一化后统一展示为真实名称。后缀循环剥离直到没有可剥离后缀；若剥离后为空
/// （名称本身只有一个后缀），保留原名称，避免展示空字符串。
pub fn normalize_bluetooth_name(name: &str) -> String {
    let mut current = name.trim().to_string();
    loop {
        let mut stripped = None;
        for suffix in NAME_SUFFIXES {
            if let Some(rest) = strip_name_suffix(&current, suffix) {
                stripped = Some(rest);
                break;
            }
        }
        match stripped {
            Some(rest) if !rest.is_empty() => current = rest,
            _ => break,
        }
    }
    current
}

/// 剥离一个尾部后缀；允许后缀被括号包裹，如 `(Stereo)`、`（免提）`。
fn strip_name_suffix(text: &str, suffix: &str) -> Option<String> {
    let trimmed = text.trim_end();
    if let Some(head) = strip_plain_suffix(trimmed, suffix) {
        return Some(head.trim_end().to_string());
    }
    let inner = trimmed
        .strip_suffix(')')
        .or_else(|| trimmed.strip_suffix('）'))?;
    let head = strip_plain_suffix(inner.trim_end(), suffix)?;
    let head = head.trim_end();
    let head = head.strip_suffix('(').or_else(|| head.strip_suffix('（'))?;
    Some(head.trim_end().to_string())
}

/// 大小写不敏感地判断并剥离尾部后缀，返回剩余部分（保留原始大小写）。
fn strip_plain_suffix(text: &str, suffix: &str) -> Option<String> {
    if !text.to_lowercase().ends_with(suffix) {
        return None;
    }
    let keep = text.chars().count().checked_sub(suffix.chars().count())?;
    Some(text.chars().take(keep).collect())
}

/// 设备去重键：优先蓝牙地址，无地址时回退到小写名称。
pub fn dedupe_key(device: &PeripheralInfo) -> String {
    if let Some(address) = normalize_address(&device.id) {
        return format!("bt:{address}");
    }
    if let Some(address) = device.serial.as_deref().and_then(normalize_address) {
        return format!("bt:{address}");
    }
    format!("bt:name:{}", device.name.trim().to_lowercase())
}

/// 蓝牙连接信息。
pub fn bluetooth_connection() -> ConnectionInfo {
    ConnectionInfo {
        kind: "bluetooth".to_string(),
        evidence: "system".to_string(),
        confidence: "high".to_string(),
    }
}

/// 合法电量百分比：有限值且在 `0..=100` 之间。
pub fn valid_percent(percent: f64) -> Option<f64> {
    (percent.is_finite() && (0.0..=100.0).contains(&percent)).then_some(percent)
}

/// 构造电量信息；越界或非有限值按「无百分比」处理，但仍保留来源。
pub fn battery_info(percent: Option<f64>, charging: bool, source: &str, now: i64) -> BatteryInfo {
    BatteryInfo {
        percent: percent.and_then(valid_percent),
        charging,
        source: source.to_string(),
        updated_at: Some(now),
        stale: false,
    }
}

/// 合并两条指向同一物理设备的记录，`left` 作为基础，`right` 用于补齐与升级。
pub fn merge_two(left: PeripheralInfo, right: PeripheralInfo) -> PeripheralInfo {
    let mut merged = left;

    if battery_better(right.battery.as_ref(), merged.battery.as_ref()) {
        merged.battery = right.battery.clone();
    }

    if name_better(&right.name, &merged.name) {
        merged.name = right.name.clone();
    }

    if merged.vendor.is_none() {
        merged.vendor = right.vendor.clone();
    }
    if merged.model.is_none() {
        merged.model = right.model.clone();
    }
    if merged.serial.is_none() {
        merged.serial = right.serial.clone();
    }

    merged.connected = merged.connected || right.connected;

    if (merged.kind.is_empty() || merged.kind == "other")
        && right.kind != "other"
        && !right.kind.is_empty()
    {
        merged.kind = right.kind.clone();
    }

    if !has_address(&merged.id)
        && (has_address(&right.id) || (merged.id.trim().is_empty() && !right.id.trim().is_empty()))
    {
        merged.id = right.id.clone();
    }

    merged.connection = bluetooth_connection();
    merged
}

/// 按 [`dedupe_key`] 合并设备列表，保持首次出现顺序。
pub fn merge_devices(devices: Vec<PeripheralInfo>) -> Vec<PeripheralInfo> {
    let mut merged: Vec<PeripheralInfo> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();

    for device in devices {
        let key = dedupe_key(&device);
        match positions.get(&key) {
            Some(&position) => {
                let existing = std::mem::take(&mut merged[position]);
                merged[position] = merge_two(existing, device);
            }
            None => {
                positions.insert(key, merged.len());
                merged.push(device);
            }
        }
    }

    merged
}

fn has_address(id: &str) -> bool {
    normalize_address(id).is_some()
}

fn battery_tier(battery: Option<&BatteryInfo>) -> u8 {
    match battery {
        Some(battery) if battery.percent.is_some() && !battery.stale => 3,
        Some(battery) if battery.percent.is_some() => 2,
        Some(_) => 1,
        None => 0,
    }
}

fn source_rank(source: &str) -> u8 {
    match source {
        SOURCE_PMSET_ACCPS => 6,
        SOURCE_IOBLUETOOTH => 5,
        SOURCE_IOKIT => 4,
        SOURCE_CLASSIC_BT => 3,
        SOURCE_BLE_GATT => 2,
        SOURCE_SYSTEM_PROFILER => 1,
        _ => 0,
    }
}

fn battery_better(candidate: Option<&BatteryInfo>, current: Option<&BatteryInfo>) -> bool {
    let candidate_tier = battery_tier(candidate);
    let current_tier = battery_tier(current);
    if candidate_tier != current_tier {
        return candidate_tier > current_tier;
    }
    match (candidate, current) {
        (Some(candidate), Some(current)) => {
            source_rank(&candidate.source) > source_rank(&current.source)
        }
        (Some(_), None) => true,
        _ => false,
    }
}

fn is_generic_name(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    lower.is_empty() || GENERIC_NAMES.contains(&lower.as_str())
}

fn name_better(candidate: &str, current: &str) -> bool {
    let candidate = candidate.trim();
    let current = current.trim();
    if candidate.is_empty() {
        return false;
    }
    if current.is_empty() {
        return true;
    }
    match (is_generic_name(candidate), is_generic_name(current)) {
        (false, true) => true,
        (true, false) => false,
        _ => candidate.chars().count() > current.chars().count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> PeripheralInfo {
        PeripheralInfo {
            id: id.to_string(),
            name: name.to_string(),
            kind: "other".to_string(),
            connection: bluetooth_connection(),
            connected: true,
            ..PeripheralInfo::default()
        }
    }

    fn battery(percent: Option<f64>, source: &str, stale: bool) -> BatteryInfo {
        BatteryInfo {
            percent,
            charging: false,
            source: source.to_string(),
            updated_at: Some(1),
            stale,
        }
    }

    #[test]
    fn normalizes_common_address_formats() {
        assert_eq!(
            normalize_address("aa-bb-cc-dd-ee-ff").as_deref(),
            Some("AABBCCDDEEFF")
        );
        assert_eq!(
            normalize_address("AA:BB:CC:DD:EE:FF").as_deref(),
            Some("AABBCCDDEEFF")
        );
        assert_eq!(
            normalize_address(r"BTHENUM\DEV_AABBCCDDEEFF").as_deref(),
            Some("AABBCCDDEEFF")
        );
        assert_eq!(
            normalize_address(r"BTHLE\DEV_AABBCCDDEEFF&0011").as_deref(),
            Some("AABBCCDDEEFF")
        );
        assert_eq!(
            normalize_address(r"BTHENUM\DEV_112233445566&COL01").as_deref(),
            Some("112233445566")
        );
        assert!(normalize_address("aa-bb-cc-dd").is_none());
        assert!(normalize_address("USB\\VID_046D&PID_C52B").is_none());
        // HID over GATT 的 GUID/VID 片段不能被误识别成蓝牙地址。
        assert!(
            normalize_address(r"HID\{00001124-0000-1000-8000-00805F9B34FB}_VID&0001046D").is_none()
        );
    }

    #[test]
    fn instance_id_only_parses_bluetooth_prefixes() {
        assert_eq!(
            address_from_instance_id(r"BTHENUM\DEV_AABBCCDDEEFF").as_deref(),
            Some("AABBCCDDEEFF")
        );
        assert_eq!(
            address_from_instance_id(r"bthle\DEV_112233445566").as_deref(),
            Some("112233445566")
        );
        assert!(address_from_instance_id(r"HID\VID_046D&PID_C52B").is_none());
        assert!(address_from_instance_id(r"USB\VID_046D&PID_C52B").is_none());
    }

    #[test]
    fn dedupe_key_prefers_address_then_name() {
        let mut with_serial = device("", "MX Keys");
        with_serial.serial = Some("AABBCCDDEEFF".to_string());
        assert_eq!(dedupe_key(&with_serial), "bt:AABBCCDDEEFF");

        let by_id = device("AABBCCDDEEFF", "MX Keys");
        assert_eq!(dedupe_key(&by_id), "bt:AABBCCDDEEFF");

        let by_name = device("BTHENUM\\DEV_1234", "MX Keys");
        assert_eq!(dedupe_key(&by_name), "bt:name:mx keys");
    }

    #[test]
    fn merge_prefers_fresh_percent_then_source_rank() {
        let mut profiler = device("AABBCCDDEEFF", "MX Master 3");
        profiler.battery = Some(battery(Some(80.0), SOURCE_SYSTEM_PROFILER, false));
        let mut iokit = device("AABBCCDDEEFF", "MX Master 3");
        iokit.battery = Some(battery(Some(70.0), SOURCE_IOKIT, false));

        // 同为新鲜百分比：来源等级 IOKit 更高。
        let merged = merge_two(profiler.clone(), iokit.clone());
        assert_eq!(merged.battery.as_ref().and_then(|b| b.percent), Some(70.0));
        assert_eq!(
            merged.battery.as_ref().map(|b| b.source.as_str()),
            Some(SOURCE_IOKIT)
        );

        // 新鲜百分比优先于 stale 百分比，即使来源等级更低。
        let mut stale_iokit = iokit;
        stale_iokit.battery = Some(battery(Some(20.0), SOURCE_IOKIT, true));
        let merged = merge_two(profiler, stale_iokit);
        assert_eq!(merged.battery.as_ref().and_then(|b| b.percent), Some(80.0));

        // 任一有值优先于完全没有电量。
        let empty = device("AABBCCDDEEFF", "MX Master 3");
        let merged = merge_two(empty, merged);
        assert_eq!(merged.battery.as_ref().and_then(|b| b.percent), Some(80.0));
    }

    #[test]
    fn merge_prefers_pmset_accessory_battery_over_iokit() {
        let mut iokit = device("AABBCCDDEEFF", "Keychron K3 Max");
        iokit.battery = Some(battery(Some(100.0), SOURCE_IOKIT, false));
        let mut pmset = device("pmset:keychron k3 max", "Keychron K3 Max");
        pmset.battery = Some(battery(Some(99.0), SOURCE_PMSET_ACCPS, false));

        let merged = merge_two(iokit, pmset);
        assert_eq!(merged.battery.as_ref().and_then(|b| b.percent), Some(99.0));
        assert_eq!(
            merged.battery.as_ref().map(|b| b.source.as_str()),
            Some(SOURCE_PMSET_ACCPS)
        );
    }

    #[test]
    fn merge_prefers_iobluetooth_over_iokit_but_pmset_over_iobluetooth() {
        let mut iokit = device("AABBCCDDEEFF", "HUAWEI FreeBuds Pro");
        iokit.battery = Some(battery(Some(60.0), SOURCE_IOKIT, false));
        let mut iobluetooth = device("AABBCCDDEEFF", "HUAWEI FreeBuds Pro");
        iobluetooth.battery = Some(battery(Some(80.0), SOURCE_IOBLUETOOTH, false));

        let merged = merge_two(iokit, iobluetooth);
        assert_eq!(merged.battery.as_ref().and_then(|b| b.percent), Some(80.0));
        assert_eq!(
            merged.battery.as_ref().map(|b| b.source.as_str()),
            Some(SOURCE_IOBLUETOOTH)
        );

        let mut pmset = device("AABBCCDDEEFF", "HUAWEI FreeBuds Pro");
        pmset.battery = Some(battery(Some(70.0), SOURCE_PMSET_ACCPS, false));
        let merged = merge_two(merged, pmset);
        assert_eq!(merged.battery.as_ref().and_then(|b| b.percent), Some(70.0));
        assert_eq!(
            merged.battery.as_ref().map(|b| b.source.as_str()),
            Some(SOURCE_PMSET_ACCPS)
        );
    }

    #[test]
    fn merge_prefers_non_generic_longer_name() {
        let left = device("AABBCCDDEEFF", "Bluetooth Device");
        let mut right = device("AABBCCDDEEFF", "MX Keys");
        right.kind = "keyboard".to_string();
        right.vendor = Some("Logitech".to_string());

        let merged = merge_two(left, right);
        assert_eq!(merged.name, "MX Keys");
        assert_eq!(merged.kind, "keyboard");
        assert_eq!(merged.vendor.as_deref(), Some("Logitech"));
        assert_eq!(merged.connection.kind, "bluetooth");
        assert_eq!(merged.connection.evidence, "system");
        assert_eq!(merged.connection.confidence, "high");
    }

    #[test]
    fn merge_defaults_name_to_address_when_left_is_empty() {
        let left = device("", "");
        let right = device("AABBCCDDEEFF", "MX Master 3");
        let merged = merge_two(left, right);
        assert_eq!(merged.name, "MX Master 3");
        assert_eq!(merged.id, "AABBCCDDEEFF");
    }

    #[test]
    fn merge_devices_merges_by_address_and_keeps_order() {
        let mut generic = device("AABBCCDDEEFF", "Wireless Device");
        generic.battery = Some(battery(Some(55.0), SOURCE_SYSTEM_PROFILER, false));
        let mut named = device("aa:bb:cc:dd:ee:ff", "MX Master 3");
        named.battery = Some(battery(Some(60.0), SOURCE_IOKIT, false));
        let other = device("112233445566", "MX Keys");

        let merged = merge_devices(vec![generic, named, other]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].name, "MX Master 3");
        assert_eq!(
            merged[0].battery.as_ref().and_then(|b| b.percent),
            Some(60.0)
        );
        assert_eq!(merged[1].name, "MX Keys");
    }

    #[test]
    fn merge_devices_without_address_merges_by_name() {
        let first = device("", "MX Keys");
        let second = device("", "mx keys");

        let merged = merge_devices(vec![first, second]);
        assert_eq!(merged.len(), 1);
    }

    #[test]
    fn normalizes_bluetooth_audio_service_suffixes() {
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro Avrcp 传输"),
            "HUAWEI FreeBuds Pro"
        );
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro Hands-Free AG Audio"),
            "HUAWEI FreeBuds Pro"
        );
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro Stereo"),
            "HUAWEI FreeBuds Pro"
        );
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro 免提"),
            "HUAWEI FreeBuds Pro"
        );
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro 麦克风"),
            "HUAWEI FreeBuds Pro"
        );
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro Microphone"),
            "HUAWEI FreeBuds Pro"
        );
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro AVRCP Transport"),
            "HUAWEI FreeBuds Pro"
        );
    }

    #[test]
    fn normalize_bluetooth_name_handles_brackets_and_edges() {
        assert_eq!(normalize_bluetooth_name("MX Keys"), "MX Keys");
        assert_eq!(normalize_bluetooth_name("  MX Keys  "), "MX Keys");
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro (Stereo)"),
            "HUAWEI FreeBuds Pro"
        );
        assert_eq!(
            normalize_bluetooth_name("HUAWEI FreeBuds Pro（免提）"),
            "HUAWEI FreeBuds Pro"
        );
        // 名称本身只有后缀时保留原名称，不能返回空字符串，也不能 panic。
        assert_eq!(normalize_bluetooth_name("Stereo"), "Stereo");
        assert_eq!(normalize_bluetooth_name(""), "");
    }

    #[test]
    fn valid_percent_rejects_out_of_range() {
        assert_eq!(valid_percent(0.0), Some(0.0));
        assert_eq!(valid_percent(100.0), Some(100.0));
        assert_eq!(valid_percent(101.0), None);
        assert_eq!(valid_percent(-1.0), None);
        assert_eq!(valid_percent(f64::NAN), None);
        assert_eq!(valid_percent(f64::INFINITY), None);
    }

    #[test]
    fn battery_info_sets_source_and_rejects_invalid_percent() {
        let info = battery_info(Some(85.0), true, SOURCE_IOKIT, 42);
        assert_eq!(info.percent, Some(85.0));
        assert!(info.charging);
        assert_eq!(info.source, SOURCE_IOKIT);
        assert_eq!(info.updated_at, Some(42));

        let invalid = battery_info(Some(150.0), false, SOURCE_CLASSIC_BT, 42);
        assert_eq!(invalid.percent, None);
        assert_eq!(invalid.source, SOURCE_CLASSIC_BT);
    }
}
