//! Razer 2.4G 鼠标电量（Windows HID feature report）。
//!
//! 协议事实来自 OpenRazer / openrazer-win / uchroma 的公开逆向资料（GPL-2.0）：
//! 90 字节控制报告、report id `0x00`、CRC 为字节 2..87 的 XOR、电量命令
//! `0x07/0x80`、充电状态 `0x07/0x84`、成功状态 `0x02`。这里仅按公开字段独立实现，
//! 未复制上述项目的代码。
//!
//! 报告构造、CRC、响应解析与合并逻辑都是纯函数，可在 macOS 上做无硬件单元测试；
//! 真正访问 `hidapi` 的采集只在 Windows 编译。

// 非 Windows 平台只有纯函数与测试会用到该模块的部分条目，统一放行未使用告警。
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::collections::HashMap;
use std::fmt;

use super::PeripheralScan;
use crate::modules::devices::model::{BatteryInfo, ConnectionInfo, PeripheralInfo};

/// Razer 的 USB vendor id。
pub const VENDOR_ID: u16 = 0x1532;
/// 控制报告长度（不含 report id）。
pub const REPORT_LEN: usize = 90;
/// feature report 缓冲区长度：report id `0x00` + 90 字节报告。
pub const FEATURE_BUFFER: usize = REPORT_LEN + 1;
/// 报告参数区长度。
pub const ARGUMENT_LEN: usize = 80;

/// 电量命令 class。
pub const BATTERY_CLASS: u8 = 0x07;
/// 电量查询命令 id。
pub const BATTERY_ID: u8 = 0x80;
/// 充电状态查询命令 id。
pub const CHARGING_ID: u8 = 0x84;

/// 成功响应状态码。
pub const STATUS_SUCCESS: u8 = 0x02;
/// 设备忙状态码，可重试。
pub const STATUS_BUSY: u8 = 0x01;

/// 依次尝试的事务 ID。
pub const TXIDS: [u8; 4] = [0x1F, 0x3F, 0xFF, 0x9F];

/// 电量查询请求的 data size（命令携带一个占位参数）。
pub const REQUEST_DATA_SIZE: u8 = 1;

/// 单个扫描轮次最多尝试的 HID 接口数，避免阻塞设备页。
pub const MAX_CANDIDATES: usize = 12;

/// 电量数据来源标记；前端据此展示 Razer 失败降级卡片。
pub const SOURCE: &str = "razer_hid";

const OFFSET_STATUS: usize = 0;
const OFFSET_TRANSACTION_ID: usize = 1;
const OFFSET_DATA_SIZE: usize = 5;
const OFFSET_CLASS: usize = 6;
const OFFSET_ID: usize = 7;
const OFFSET_ARGS: usize = 8;
const OFFSET_CRC: usize = 88;

/// Razer HID 交互错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RazerError {
    /// 设备忙，可重试。
    Busy,
    /// 非成功状态码。
    Status(u8),
    /// 响应的 class / id 与请求不匹配。
    UnexpectedResponse,
    /// 响应声明的 data size 超出报告容量。
    InvalidDataSize(u8),
    /// hidapi 读写失败。
    Transport(String),
}

impl fmt::Display for RazerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RazerError::Busy => write!(formatter, "设备忙"),
            RazerError::Status(code) => write!(formatter, "Razer 响应状态 0x{code:02X}"),
            RazerError::UnexpectedResponse => write!(formatter, "Razer 响应与请求不匹配"),
            RazerError::InvalidDataSize(size) => {
                write!(formatter, "Razer 响应数据长度异常：{size}")
            }
            RazerError::Transport(error) => write!(formatter, "Razer HID 传输失败：{error}"),
        }
    }
}

// ---------------------------------------------------------------- 协议帧（纯函数）

/// 构造 90 字节 Razer 控制报告。
///
/// 布局：`status | transaction_id | remaining(2) | protocol | data_size | class | id |
/// arguments(80) | crc | reserved`。
pub fn build_report(txid: u8, class: u8, id: u8, data_size: u8, args: &[u8]) -> [u8; REPORT_LEN] {
    let mut report = [0u8; REPORT_LEN];
    report[OFFSET_TRANSACTION_ID] = txid;
    report[OFFSET_DATA_SIZE] = data_size.min(ARGUMENT_LEN as u8);
    report[OFFSET_CLASS] = class;
    report[OFFSET_ID] = id;

    let length = args.len().min(ARGUMENT_LEN);
    report[OFFSET_ARGS..OFFSET_ARGS + length].copy_from_slice(&args[..length]);

    let crc = calculate_crc(&report);
    report[OFFSET_CRC] = crc;
    report
}

/// 计算 CRC：字节 2..87（不含 88 及之后）逐字节 XOR。
pub fn calculate_crc(report: &[u8]) -> u8 {
    let end = report.len().min(OFFSET_CRC);
    report
        .get(2..end)
        .map(|bytes| bytes.iter().fold(0u8, |crc, byte| crc ^ byte))
        .unwrap_or(0)
}

/// 解析设备响应：要求状态成功、class / id 匹配、data size 有效，返回参数区。
pub fn parse_response(report: &[u8; REPORT_LEN], class: u8, id: u8) -> Result<Vec<u8>, RazerError> {
    let status = report[OFFSET_STATUS];
    if status == STATUS_BUSY {
        return Err(RazerError::Busy);
    }
    if status != STATUS_SUCCESS {
        return Err(RazerError::Status(status));
    }
    if report[OFFSET_CLASS] != class || report[OFFSET_ID] != id {
        return Err(RazerError::UnexpectedResponse);
    }

    let data_size = report[OFFSET_DATA_SIZE];
    if data_size as usize > ARGUMENT_LEN {
        return Err(RazerError::InvalidDataSize(data_size));
    }
    Ok(report[OFFSET_ARGS..OFFSET_ARGS + data_size as usize].to_vec())
}

/// 原始电量字节换算为百分比：`raw * 100 / 255`。
pub fn battery_percent(raw: u8) -> f64 {
    f64::from(raw) * 100.0 / 255.0
}

/// 依次用 [`TXIDS`] 发起请求，返回第一个成功响应及对应事务 ID。
pub fn try_transactions<F>(mut request: F) -> Option<(u8, Vec<u8>)>
where
    F: FnMut(u8) -> Result<Vec<u8>, RazerError>,
{
    for txid in TXIDS {
        if let Ok(args) = request(txid) {
            return Some((txid, args));
        }
    }
    None
}

// ---------------------------------------------------------------- 候选与合并（纯函数）

/// 一个 Razer HID 接口的候选信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidCandidate {
    pub path: String,
    pub product_id: u16,
    pub serial: Option<String>,
    pub product: String,
    pub interface: i32,
}

/// 按 serial 或 (product_id, product_string) 把 HID 接口归到同一物理设备，最多 `max` 个设备。
pub fn group_candidates(
    candidates: impl IntoIterator<Item = HidCandidate>,
    max: usize,
) -> Vec<Vec<HidCandidate>> {
    let mut positions: HashMap<String, usize> = HashMap::new();
    let mut grouped: Vec<Vec<HidCandidate>> = Vec::new();
    for candidate in candidates {
        let key = candidate_key(&candidate);
        if let Some(&position) = positions.get(&key) {
            grouped[position].push(candidate);
            continue;
        }
        if grouped.len() >= max {
            continue;
        }
        positions.insert(key, grouped.len());
        grouped.push(vec![candidate]);
    }
    grouped
}

/// 依次尝试同一物理设备的 HID 接口，返回第一个成功读数及其候选接口。
pub fn first_success<'a, T>(
    group: &'a [HidCandidate],
    mut query: impl FnMut(&HidCandidate) -> Option<T>,
) -> Option<(&'a HidCandidate, T)> {
    group
        .iter()
        .find_map(|candidate| query(candidate).map(|value| (candidate, value)))
}

fn candidate_key(candidate: &HidCandidate) -> String {
    if let Some(serial) = normalized_serial(candidate.serial.as_deref()) {
        return format!("serial:{}", serial.to_lowercase());
    }
    format!(
        "pid:{:04x}|{}",
        candidate.product_id,
        candidate.product.trim().to_lowercase()
    )
}

/// 生成稳定的设备 id。
pub fn candidate_id(candidate: &HidCandidate) -> String {
    if let Some(serial) = normalized_serial(candidate.serial.as_deref()) {
        return format!("razer:{serial}");
    }
    if !candidate.product.trim().is_empty() {
        format!(
            "razer:{:04x}:{}",
            candidate.product_id,
            candidate.product.trim().to_lowercase()
        )
    } else {
        format!("razer:{:04x}:{}", candidate.product_id, candidate.interface)
    }
}

fn normalized_serial(serial: Option<&str>) -> Option<&str> {
    serial.map(str::trim).filter(|serial| !serial.is_empty())
}

fn normalize_name(name: &str) -> String {
    name.trim().to_lowercase()
}

fn is_razer_like(device: &PeripheralInfo) -> bool {
    device
        .vendor
        .as_deref()
        .map(|vendor| vendor.to_lowercase().contains("razer"))
        .unwrap_or(false)
        || device
            .battery
            .as_ref()
            .map(|battery| battery.source == SOURCE)
            .unwrap_or(false)
}

const GENERIC_NAMES: [&str; 7] = [
    "hid-compliant mouse",
    "hid-compliant device",
    "usb input device",
    "hid device",
    "razer",
    "razer hid device",
    "mouse",
];

/// HID product string 为空或过于通用时，无法作为设备名展示。
pub fn is_generic_name(name: &str) -> bool {
    let lower = normalize_name(name);
    lower.is_empty() || GENERIC_NAMES.contains(&lower.as_str())
}

/// 选择展示名称：优先 HID product string，空 / 通用时复用 PnP 中的 Razer 名称。
pub fn resolve_name(product: &str, scan: &PeripheralScan) -> String {
    let product = product.trim();
    if !is_generic_name(product) {
        return product.to_string();
    }

    if let Some(name) = scan
        .devices
        .iter()
        .filter(|device| is_razer_like(device))
        .map(|device| device.name.trim())
        .find(|name| !name.is_empty() && !is_generic_name(name))
    {
        return name.to_string();
    }

    if product.is_empty() {
        "Razer 无线鼠标".to_string()
    } else {
        product.to_string()
    }
}

const WIRELESS_MOUSE_KEYWORDS: [&str; 16] = [
    "mouse",
    "hyperspeed",
    "wireless",
    "2.4g",
    "2.4",
    "dongle",
    "receiver",
    "basilisk",
    "deathadder",
    "viper",
    "naga",
    "orochi",
    "atalanta",
    "鼠标",
    "无线",
    "接收器",
];

/// 名称 / 扫描上下文是否指向 Razer 无线鼠标。
pub fn looks_like_wireless_mouse(product: &str, scan: &PeripheralScan) -> bool {
    if contains_wireless_mouse_keyword(product) {
        return true;
    }
    scan.devices
        .iter()
        .any(|device| is_razer_like(device) && contains_wireless_mouse_keyword(&device.name))
}

fn contains_wireless_mouse_keyword(text: &str) -> bool {
    let lower = text.to_lowercase();
    WIRELESS_MOUSE_KEYWORDS
        .iter()
        .any(|keyword| lower.contains(keyword))
}

fn wireless_connection() -> ConnectionInfo {
    ConnectionInfo {
        kind: "wireless_24g".to_string(),
        evidence: "vendor_report".to_string(),
        confidence: "high".to_string(),
    }
}

/// 构造 Razer 2.4G 鼠标条目；`reading` 为 `None` 时生成电量不可用的降级条目。
pub fn build_device(
    id: String,
    name: String,
    serial: Option<String>,
    reading: Option<(f64, bool)>,
    now: i64,
) -> PeripheralInfo {
    let (percent, charging, stale) = match reading {
        Some((percent, charging)) => (Some(percent), charging, false),
        None => (None, false, true),
    };

    PeripheralInfo {
        id,
        name,
        kind: "mouse".to_string(),
        connection: wireless_connection(),
        vendor: Some("Razer".to_string()),
        model: None,
        serial,
        connected: true,
        battery: Some(BatteryInfo {
            percent,
            charging,
            source: SOURCE.to_string(),
            updated_at: (!stale).then_some(now),
            stale,
        }),
    }
}

/// 把 Razer 结果并入外设清单。
///
/// 已有 Razer 设备的 serial 或名称匹配时更新电量与连接方式，避免重复卡片；
/// 没有匹配才追加。
pub fn merge_into(scan: &mut PeripheralScan, device: PeripheralInfo) {
    let Some(position) = find_existing(scan, &device) else {
        scan.devices.push(device);
        return;
    };

    let target = &mut scan.devices[position];
    target.connection = device.connection;
    target.vendor = Some("Razer".to_string());
    if target.name.trim().is_empty() || is_generic_name(&target.name) {
        target.name = device.name;
    }
    if target.kind == "other" {
        target.kind = "mouse".to_string();
    }
    if target.serial.is_none() {
        target.serial = device.serial;
    }
    target.connected = true;

    if let Some(battery) = device.battery {
        // 成功读数优先；降级读数不覆盖已知百分比。
        let should_upgrade = battery.percent.is_some()
            || target
                .battery
                .as_ref()
                .map(|existing| existing.percent.is_none())
                .unwrap_or(true);
        if should_upgrade {
            target.battery = Some(battery);
        }
    }
}

fn find_existing(scan: &PeripheralScan, device: &PeripheralInfo) -> Option<usize> {
    let serial = normalized_serial(device.serial.as_deref());
    let name = normalize_name(&device.name);

    scan.devices.iter().position(|existing| {
        if let Some(serial) = serial {
            if normalized_serial(existing.serial.as_deref())
                .is_some_and(|existing| existing.eq_ignore_ascii_case(serial))
            {
                return true;
            }
        }
        is_razer_like(existing) && !name.is_empty() && normalize_name(&existing.name) == name
    })
}

/// HID 全部失败时，为清单中已存在、看起来像无线鼠标的 Razer 设备补上降级电量。
///
/// 返回被标记的设备数。
pub fn degrade_existing_razer(scan: &mut PeripheralScan, now: i64) -> usize {
    let mut degraded = 0;
    for device in &mut scan.devices {
        if !is_razer_like(device) {
            continue;
        }
        // 蓝牙设备不算 2.4G，避免误把蓝牙鼠标标记为无线接收器。
        if device.connection.kind == "bluetooth" {
            continue;
        }
        if device
            .battery
            .as_ref()
            .is_some_and(|battery| battery.percent.is_some())
        {
            continue;
        }
        if !contains_wireless_mouse_keyword(&device.name) {
            continue;
        }

        device.connection = wireless_connection();
        if device.kind == "other" {
            device.kind = "mouse".to_string();
        }
        if device.battery.is_none() {
            device.battery = Some(BatteryInfo {
                percent: None,
                charging: false,
                source: SOURCE.to_string(),
                updated_at: Some(now),
                stale: true,
            });
        }
        device.connected = true;
        degraded += 1;
    }
    degraded
}

// ---------------------------------------------------------------- Windows HID 采集

#[cfg(target_os = "windows")]
use std::ffi::CString;
#[cfg(target_os = "windows")]
use std::time::Duration;

#[cfg(target_os = "windows")]
use hidapi::{HidApi, HidDevice};

#[cfg(target_os = "windows")]
use crate::models::now_ms;

#[cfg(target_os = "windows")]
const RESPONSE_DELAY: Duration = Duration::from_millis(2);
#[cfg(target_os = "windows")]
const BUSY_RETRY_DELAY: Duration = Duration::from_millis(10);
#[cfg(target_os = "windows")]
const BUSY_RETRIES: usize = 3;

/// 一次成功的电量读数。
#[cfg(target_os = "windows")]
struct Reading {
    percent: f64,
    charging: bool,
}

/// 枚举 Razer HID 接口并把电量结果并入外设清单。
///
/// 失败只用于降级展示，不影响 SetupAPI / 蓝牙 / BLE 的采集结果。
#[cfg(target_os = "windows")]
pub fn collect(scan: &mut PeripheralScan) -> Vec<String> {
    let mut warnings = Vec::new();
    let now = now_ms();

    let api = match HidApi::new() {
        Ok(api) => api,
        Err(error) => {
            warnings.push(format!("Razer 电量读取不可用：{error}"));
            degrade_existing_razer(scan, now);
            return warnings;
        }
    };

    let candidates = group_candidates(
        api.device_list()
            .filter(|device| device.vendor_id() == VENDOR_ID)
            .map(|device| HidCandidate {
                path: device.path().to_string_lossy().into_owned(),
                product_id: device.product_id(),
                serial: device.serial_number().map(str::to_string),
                product: device
                    .product_string()
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                interface: device.interface_number(),
            }),
        MAX_CANDIDATES,
    );

    let mut read_success = 0usize;
    for group in &candidates {
        // 同一物理设备可能暴露多个 HID 集合；逐个尝试，直到某个接口成功读到电量。
        let reading = first_success(group, |candidate| query_candidate(&api, candidate));

        let (representative, reading) = match reading {
            Some((candidate, reading)) => (candidate, Some(reading)),
            None => (&group[0], None),
        };
        let name = resolve_name(&representative.product, scan);
        let id = candidate_id(representative);

        match reading {
            Some(reading) => {
                read_success += 1;
                let device = build_device(
                    id,
                    name,
                    representative.serial.clone(),
                    Some((reading.percent, reading.charging)),
                    now,
                );
                merge_into(scan, device);
            }
            None => {
                if looks_like_wireless_mouse(&representative.product, scan) {
                    let device =
                        build_device(id, name, representative.serial.clone(), None, now);
                    merge_into(scan, device);
                }
            }
        }
    }

    // HID 全失败但 PnP 已有 Razer 设备：补降级电量，确保设备不会从页面上消失。
    if read_success == 0 {
        degrade_existing_razer(scan, now);
    }

    warnings
}

#[cfg(target_os = "windows")]
fn query_candidate(api: &HidApi, candidate: &HidCandidate) -> Option<Reading> {
    let path = CString::new(candidate.path.as_str()).ok()?;
    let device = api.open_path(&path).ok()?;

    let (_, args) =
        try_transactions(|txid| request_report(&device, txid, BATTERY_CLASS, BATTERY_ID))?;
    // 电量值位于响应参数区第 2 字节。
    let raw = *args.get(1)?;
    let percent = battery_percent(raw);

    // 充电状态读取失败时按未充电处理，不影响电量展示。
    let charging =
        try_transactions(|txid| request_report(&device, txid, BATTERY_CLASS, CHARGING_ID))
            .and_then(|(_, args)| args.get(1).copied())
            .is_some_and(|value| value != 0);

    Some(Reading { percent, charging })
}

#[cfg(target_os = "windows")]
fn request_report(device: &HidDevice, txid: u8, class: u8, id: u8) -> Result<Vec<u8>, RazerError> {
    let report = build_report(txid, class, id, REQUEST_DATA_SIZE, &[0x00]);
    let mut buffer = [0u8; FEATURE_BUFFER];
    buffer[1..].copy_from_slice(&report);

    for attempt in 0..BUSY_RETRIES {
        buffer[0] = 0x00;
        device
            .send_feature_report(&buffer)
            .map_err(|error| RazerError::Transport(error.to_string()))?;
        std::thread::sleep(RESPONSE_DELAY);

        let mut response = [0u8; FEATURE_BUFFER];
        response[0] = 0x00;
        let read = device
            .get_feature_report(&mut response)
            .map_err(|error| RazerError::Transport(error.to_string()))?;
        if read == 0 {
            if attempt + 1 < BUSY_RETRIES {
                std::thread::sleep(BUSY_RETRY_DELAY);
            }
            continue;
        }

        let mut reply = [0u8; REPORT_LEN];
        reply.copy_from_slice(&response[1..]);
        match parse_response(&reply, class, id) {
            Err(RazerError::Busy) if attempt + 1 < BUSY_RETRIES => {
                std::thread::sleep(BUSY_RETRY_DELAY);
            }
            result => return result,
        }
    }

    Err(RazerError::Busy)
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    fn scan_with(devices: Vec<PeripheralInfo>) -> PeripheralScan {
        PeripheralScan {
            devices,
            hidden_device_count: 0,
        }
    }

    fn razer_pnp(name: &str) -> PeripheralInfo {
        PeripheralInfo {
            id: format!("pnp:{name}"),
            name: name.to_string(),
            kind: "mouse".to_string(),
            connection: ConnectionInfo {
                kind: "usb".to_string(),
                evidence: "system".to_string(),
                confidence: "medium".to_string(),
            },
            vendor: Some("Razer".to_string()),
            connected: true,
            ..PeripheralInfo::default()
        }
    }

    fn candidate(path: &str, serial: Option<&str>, pid: u16, product: &str) -> HidCandidate {
        HidCandidate {
            path: path.to_string(),
            product_id: pid,
            serial: serial.map(str::to_string),
            product: product.to_string(),
            interface: 1,
        }
    }

    #[test]
    fn builds_battery_request_with_valid_crc() {
        let report = build_report(TXIDS[0], BATTERY_CLASS, BATTERY_ID, 1, &[0x00]);

        assert_eq!(report.len(), REPORT_LEN);
        assert_eq!(report[OFFSET_STATUS], 0x00);
        assert_eq!(report[OFFSET_TRANSACTION_ID], TXIDS[0]);
        assert_eq!(report[OFFSET_DATA_SIZE], 1);
        assert_eq!(report[OFFSET_CLASS], BATTERY_CLASS);
        assert_eq!(report[OFFSET_ID], BATTERY_ID);
        assert_eq!(report[OFFSET_ARGS], 0x00);
        assert_eq!(report[89], 0x00);

        let expected = report[2..88].iter().fold(0u8, |crc, byte| crc ^ byte);
        assert_eq!(report[OFFSET_CRC], expected);
        assert_eq!(report[OFFSET_CRC], calculate_crc(&report));
    }

    #[test]
    fn crc_xors_bytes_two_through_eighty_seven() {
        let mut data = [0u8; REPORT_LEN];
        data[2] = 0x0F;
        data[3] = 0xF0;
        data[87] = 0xAA;
        data[88] = 0x55; // CRC 本身不参与
        data[89] = 0x55; // 保留字节不参与

        assert_eq!(calculate_crc(&data), 0x0F ^ 0xF0 ^ 0xAA);
        assert_eq!(calculate_crc(&[]), 0);
        assert_eq!(calculate_crc(&[1, 2]), 0);
    }

    #[test]
    fn parses_successful_response_arguments() {
        let mut report = build_report(TXIDS[1], BATTERY_CLASS, BATTERY_ID, 2, &[0x00, 76]);
        report[OFFSET_STATUS] = STATUS_SUCCESS;
        let parsed = parse_response(&report, BATTERY_CLASS, BATTERY_ID).expect("parsed");
        assert_eq!(parsed, vec![0x00, 76]);
        assert_eq!(battery_percent(parsed[1]), 76.0 * 100.0 / 255.0);
    }

    #[test]
    fn rejects_busy_and_non_success_status() {
        let mut report = build_report(TXIDS[0], BATTERY_CLASS, BATTERY_ID, 2, &[0x00, 50]);

        report[OFFSET_STATUS] = STATUS_BUSY;
        assert_eq!(
            parse_response(&report, BATTERY_CLASS, BATTERY_ID),
            Err(RazerError::Busy)
        );

        report[OFFSET_STATUS] = 0x03;
        assert_eq!(
            parse_response(&report, BATTERY_CLASS, BATTERY_ID),
            Err(RazerError::Status(0x03))
        );
    }

    #[test]
    fn rejects_mismatched_class_or_id() {
        let mut report = build_report(TXIDS[0], BATTERY_CLASS, BATTERY_ID, 2, &[0x00, 50]);
        report[OFFSET_STATUS] = STATUS_SUCCESS;

        assert_eq!(
            parse_response(&report, BATTERY_CLASS, CHARGING_ID),
            Err(RazerError::UnexpectedResponse)
        );
        assert_eq!(
            parse_response(&report, CHARGING_ID, BATTERY_ID),
            Err(RazerError::UnexpectedResponse)
        );
    }

    #[test]
    fn rejects_invalid_data_size() {
        let mut report = build_report(TXIDS[0], BATTERY_CLASS, BATTERY_ID, 2, &[0x00, 50]);
        report[OFFSET_STATUS] = STATUS_SUCCESS;
        report[OFFSET_DATA_SIZE] = (ARGUMENT_LEN + 1) as u8;

        assert_eq!(
            parse_response(&report, BATTERY_CLASS, BATTERY_ID),
            Err(RazerError::InvalidDataSize((ARGUMENT_LEN + 1) as u8))
        );
    }

    #[test]
    fn converts_battery_boundaries() {
        assert_eq!(battery_percent(0), 0.0);
        assert!((battery_percent(127) - 49.8).abs() < 0.05);
        assert_eq!(battery_percent(255), 100.0);
    }

    #[test]
    fn tries_transaction_ids_in_order_until_success() {
        assert_eq!(TXIDS, [0x1F, 0x3F, 0xFF, 0x9F]);

        let mut tried = Vec::new();
        let result = try_transactions(|txid| {
            tried.push(txid);
            if txid == 0xFF {
                Ok(vec![0x00, 80])
            } else {
                Err(RazerError::Transport("timeout".to_string()))
            }
        });

        assert_eq!(tried, vec![0x1F, 0x3F, 0xFF]);
        assert_eq!(result, Some((0xFF, vec![0x00, 80])));
    }

    #[test]
    fn groups_interfaces_per_physical_device() {
        let grouped = group_candidates(
            [
                candidate("a", Some("SN-1"), 0x0084, "Basilisk X HyperSpeed"),
                candidate("b", Some("SN-1"), 0x0084, "Basilisk X HyperSpeed"),
                candidate("c", None, 0x0084, "Razer Mouse"),
                candidate("d", None, 0x0084, "Razer Mouse"),
            ],
            MAX_CANDIDATES,
        );
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].len(), 2);
        assert_eq!(grouped[0][0].path, "a");
        assert_eq!(grouped[0][1].path, "b");
        assert_eq!(grouped[1].len(), 2);
        assert_eq!(grouped[1][0].path, "c");
        assert_eq!(grouped[1][1].path, "d");

        let many: Vec<HidCandidate> = (0..20)
            .map(|index| {
                candidate(
                    &format!("p{index}"),
                    Some(&format!("SN-{index}")),
                    0x0084,
                    "Razer Mouse",
                )
            })
            .collect();
        assert_eq!(group_candidates(many, MAX_CANDIDATES).len(), MAX_CANDIDATES);
    }

    #[test]
    fn falls_back_to_next_interface_until_one_succeeds() {
        let grouped = group_candidates(
            [
                candidate("iface-0", Some("SN-1"), 0x0084, "Razer Mouse"),
                candidate("iface-1", Some("SN-1"), 0x0084, "Razer Mouse"),
                candidate("iface-2", Some("SN-1"), 0x0084, "Razer Mouse"),
            ],
            MAX_CANDIDATES,
        );
        assert_eq!(grouped.len(), 1);
        assert_eq!(grouped[0].len(), 3);

        let reading = first_success(&grouped[0], |candidate| {
            (candidate.path == "iface-1").then_some(42)
        });
        let (candidate, value) = reading.expect("one interface succeeds");
        assert_eq!(candidate.path, "iface-1");
        assert_eq!(value, 42);

        let none = first_success(&grouped[0], |_| None::<u8>);
        assert!(none.is_none());
    }

    #[test]
    fn merge_updates_existing_razer_device_without_duplicate() {
        let mut scan = scan_with(vec![razer_pnp("Razer Basilisk X HyperSpeed")]);

        merge_into(
            &mut scan,
            build_device(
                "razer:SN-1".to_string(),
                "Razer Basilisk X HyperSpeed".to_string(),
                Some("SN-1".to_string()),
                Some((64.0, true)),
                1_700_000_000_000,
            ),
        );

        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.connection.kind, "wireless_24g");
        assert_eq!(device.connection.evidence, "vendor_report");
        assert_eq!(device.connection.confidence, "high");
        assert_eq!(device.serial.as_deref(), Some("SN-1"));
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, Some(64.0));
        assert!(battery.charging);
        assert_eq!(battery.source, SOURCE);
        assert!(!battery.stale);
        assert_eq!(battery.updated_at, Some(1_700_000_000_000));
    }

    #[test]
    fn merge_appends_when_existing_is_not_razer() {
        let mut other = razer_pnp("Razer Basilisk X HyperSpeed");
        other.vendor = Some("Other".to_string());
        let mut scan = scan_with(vec![other]);

        merge_into(
            &mut scan,
            build_device(
                "razer:SN-1".to_string(),
                "Razer Basilisk X HyperSpeed".to_string(),
                Some("SN-1".to_string()),
                Some((50.0, false)),
                1,
            ),
        );

        assert_eq!(scan.devices.len(), 2);
    }

    #[test]
    fn degraded_device_has_no_percent_and_is_stale() {
        let device = build_device(
            "razer:SN-1".to_string(),
            "Razer Basilisk".to_string(),
            Some("SN-1".to_string()),
            None,
            1_700_000_000_000,
        );

        assert_eq!(device.kind, "mouse");
        assert_eq!(device.vendor.as_deref(), Some("Razer"));
        assert_eq!(device.connection.kind, "wireless_24g");
        assert_eq!(device.connection.evidence, "vendor_report");
        assert!(device.connected);

        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, None);
        assert!(!battery.charging);
        assert_eq!(battery.source, SOURCE);
        assert!(battery.stale);
        assert_eq!(battery.updated_at, None);
    }

    #[test]
    fn degrades_existing_razer_wireless_mouse_when_hid_fails() {
        let mut scan = scan_with(vec![razer_pnp("Razer Viper Ultimate Wireless")]);

        let degraded = degrade_existing_razer(&mut scan, 42);

        assert_eq!(degraded, 1);
        let device = &scan.devices[0];
        assert_eq!(device.connection.kind, "wireless_24g");
        assert_eq!(device.connection.evidence, "vendor_report");
        let battery = device.battery.as_ref().expect("battery");
        assert_eq!(battery.percent, None);
        assert_eq!(battery.source, SOURCE);
        assert!(battery.stale);
    }

    #[test]
    fn skips_non_wireless_or_bluetooth_razer_devices() {
        let mut keyboard = razer_pnp("Razer BlackWidow Keyboard");
        keyboard.kind = "keyboard".to_string();
        let mut bluetooth = razer_pnp("Razer Basilisk X Mouse");
        bluetooth.connection.kind = "bluetooth".to_string();
        let mut scan = scan_with(vec![keyboard, bluetooth]);

        assert_eq!(degrade_existing_razer(&mut scan, 42), 0);
        assert!(scan.devices.iter().all(|device| device.battery.is_none()));
        assert_eq!(scan.devices[1].connection.kind, "bluetooth");
    }

    #[test]
    fn generic_hid_name_reuses_pnp_name() {
        let scan = scan_with(vec![razer_pnp("Razer Basilisk X HyperSpeed")]);

        assert_eq!(
            resolve_name("HID-compliant mouse", &scan),
            "Razer Basilisk X HyperSpeed"
        );
        assert_eq!(
            resolve_name("Razer Basilisk X HyperSpeed", &scan),
            "Razer Basilisk X HyperSpeed"
        );
        assert_eq!(
            resolve_name("", &PeripheralScan::default()),
            "Razer 无线鼠标"
        );
    }

    #[test]
    fn detects_wireless_mouse_by_product_or_scan_context() {
        let empty = PeripheralScan::default();
        assert!(looks_like_wireless_mouse(
            "Razer Basilisk X HyperSpeed",
            &empty
        ));
        assert!(looks_like_wireless_mouse("Razer 无线鼠标", &empty));
        assert!(!looks_like_wireless_mouse("Razer BlackWidow", &empty));

        let scan = scan_with(vec![razer_pnp("Razer Viper Wireless")]);
        assert!(looks_like_wireless_mouse("Razer HID Device", &scan));
    }
}
