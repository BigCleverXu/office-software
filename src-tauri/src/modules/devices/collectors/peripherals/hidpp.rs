//! Logitech HID++ 2.0 电量读取（跨平台）。
//!
//! 只实现外设清单所需的最小协议子集：
//! 1. 用 `hidapi` 枚举 vendor 为 0x046D、usage page 为厂商页（≥ 0xFF00）的 HID 集合；
//! 2. 按短报文（0x10）/ 长报文（0x11）集合配对成 HID++ 端点（Unifying / Bolt / Lightspeed
//!    接收器或直连 dongle）；
//! 3. 通过 Root 特性（0x0000）解析 feature index，再依次尝试 Unified Battery 0x1004、
//!    Battery Status 0x1000、Battery Voltage 0x1001。
//!
//! 协议常量与报文布局来自 Logitech 公开的 HID++ 2.0 文档，实现为独立编写。
//! 行为参考：https://github.com/renanleonel/windows-taskbar-battery（MIT），未复制其代码。
//! 报文解析、feature index 与电量换算均为纯函数，可用录制报文做无硬件单测。

use std::collections::HashMap;
use std::ffi::CString;
use std::fmt;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};
use parking_lot::Mutex;

use super::super::Section;
use super::PeripheralScan;
use crate::models::now_ms;
use crate::modules::devices::model::{BatteryInfo, ConnectionInfo, PeripheralInfo};

/// Logitech 的 USB vendor id。
pub const LOGITECH_VENDOR_ID: u16 = 0x046D;

/// HID++ 短报文 report id。
pub const REPORT_SHORT: u8 = 0x10;
/// HID++ 长报文 report id（20 字节）。
pub const REPORT_LONG: u8 = 0x11;
/// 长报文长度（含 report id）。
pub const LONG_REPORT_LEN: usize = 20;
/// 直连设备的 HID++ device index。
pub const DEVICE_INDEX_DIRECT: u8 = 0xFF;
/// 接收器后配对设备的 HID++ device index 范围。
pub const RECEIVER_INDEXES: std::ops::RangeInclusive<u8> = 1..=6;

/// 软件 id，用于区分本程序与其他 Logitech 软件的响应。
pub const SOFTWARE_ID: u8 = 0x0B;

/// Root 特性：查询其他特性的 index。
pub const FEATURE_ROOT: u16 = 0x0000;
/// Device Name 特性。
pub const FEATURE_DEVICE_NAME: u16 = 0x0005;
/// Battery Status 特性（百分比 + 充电状态）。
pub const FEATURE_BATTERY_STATUS: u16 = 0x1000;
/// Battery Voltage 特性（毫伏 + 充电标志）。
pub const FEATURE_BATTERY_VOLTAGE: u16 = 0x1001;
/// Unified Battery 特性（百分比 + 充电状态）。
pub const FEATURE_UNIFIED_BATTERY: u16 = 0x1004;

/// HID++ 1.0 错误码：该接收器索引上没有配对设备。
pub const ERROR_UNKNOWN_DEVICE: u8 = 0x08;

const REQUEST_TIMEOUT: Duration = Duration::from_millis(600);

/// HID++ 交互错误。无法解析的报文、超时与传输错误都不应导致 panic。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HidppError {
    /// 设备休眠或关机，在超时时间内没有匹配响应。
    Timeout,
    /// 设备或接收器返回协议错误码。
    Protocol(u8),
    /// hidapi 读写失败。
    Transport(String),
}

impl fmt::Display for HidppError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HidppError::Timeout => write!(formatter, "超时"),
            HidppError::Protocol(code) => write!(formatter, "HID++ 错误码 0x{code:02X}"),
            HidppError::Transport(error) => write!(formatter, "{error}"),
        }
    }
}

// ---------------------------------------------------------------- 协议帧（纯函数）

/// 构造 HID++ 2.0 长报文请求：
/// `[0x11, deviceIndex, featureIndex, (function << 4) | swId, params..]`。
pub fn build_request(
    device_index: u8,
    feature_index: u8,
    function: u8,
    params: &[u8],
) -> [u8; LONG_REPORT_LEN] {
    let mut frame = [0u8; LONG_REPORT_LEN];
    frame[0] = REPORT_LONG;
    frame[1] = device_index;
    frame[2] = feature_index;
    frame[3] = (function << 4) | SOFTWARE_ID;
    let length = params.len().min(LONG_REPORT_LEN - 4);
    frame[4..4 + length].copy_from_slice(&params[..length]);
    frame
}

/// 一次响应帧相对当前请求的归类结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// 匹配本次请求，参数部分固定为 16 字节。
    Parameters([u8; 16]),
    /// 匹配本次请求的协议错误。
    ProtocolError(u8),
    /// 不是本次请求的响应（其他软件、其他设备或迟到的旧响应）。
    Unrelated,
}

/// 解析一帧 HID++ 响应，判断是否属于 `deviceIndex + featureIndex + function` 的请求。
pub fn parse_reply(frame: &[u8], device_index: u8, feature_index: u8, function: u8) -> Reply {
    let expected_function = (function << 4) | SOFTWARE_ID;
    if frame.len() < 6
        || !matches!(frame[0], REPORT_SHORT | REPORT_LONG)
        || frame[1] != device_index
    {
        return Reply::Unrelated;
    }

    // HID++ 2.0 错误（0xFF）或接收器回退的 HID++ 1.0 错误（0x8F）：
    // [reportId, deviceIndex, 0xFF|0x8F, featureIndex, functionSwId, errorCode]
    if (frame[2] == 0xFF || frame[2] == 0x8F)
        && frame[3] == feature_index
        && frame[4] == expected_function
    {
        return Reply::ProtocolError(frame[5]);
    }

    if frame[2] != feature_index || frame[3] != expected_function {
        return Reply::Unrelated;
    }

    let mut params = [0u8; 16];
    let length = (frame.len() - 4).min(16);
    params[..length].copy_from_slice(&frame[4..4 + length]);
    Reply::Parameters(params)
}

/// Root 特性查询响应：第一个字节是 feature index，0 表示该特性不存在。
pub fn parse_feature_index(params: &[u8]) -> Option<u8> {
    params.first().copied().filter(|index| *index != 0)
}

/// 一次可用的电量读数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatteryReading {
    /// 0–100 的百分比。
    pub percent: f64,
    pub charging: bool,
    /// 由电压特性推导时为毫伏；百分比特性为 `None`。
    pub millivolts: Option<u16>,
    /// 提供读数的 HID++ 特性 id。
    pub feature: u16,
}

/// 解析电量特性响应。字段不足或数值越界时返回 `None`，不 panic。
pub fn parse_battery_reply(feature: u16, params: &[u8]) -> Option<BatteryReading> {
    match feature {
        FEATURE_UNIFIED_BATTERY => {
            let percent = *params.first()?;
            if percent > 100 {
                return None;
            }
            Some(BatteryReading {
                percent: f64::from(percent),
                charging: params
                    .get(2)
                    .copied()
                    .is_some_and(|status| matches!(status, 1 | 2)),
                millivolts: None,
                feature,
            })
        }
        FEATURE_BATTERY_STATUS => {
            let percent = *params.first()?;
            if percent > 100 {
                return None;
            }
            Some(BatteryReading {
                percent: f64::from(percent),
                charging: params
                    .get(2)
                    .copied()
                    .is_some_and(|status| matches!(status, 1 | 2 | 4)),
                millivolts: None,
                feature,
            })
        }
        FEATURE_BATTERY_VOLTAGE => {
            if params.len() < 2 {
                return None;
            }
            let millivolts = u16::from_be_bytes([params[0], params[1]]);
            // 0 mV 或明显越界的读数视为无效，避免把协议噪声当成电量。
            if !(2000..=5000).contains(&millivolts) {
                return None;
            }
            Some(BatteryReading {
                percent: percent_from_millivolts(millivolts),
                charging: params
                    .get(2)
                    .copied()
                    .is_some_and(|flags| flags & 0x80 != 0),
                millivolts: Some(millivolts),
                feature,
            })
        }
        _ => None,
    }
}

/// 通用锂电池近似放电曲线（毫伏 → 百分比）。
///
/// Logitech 各型号的实测曲线不同，这里只用于电压特性设备的近似换算；
/// 百分比来源于 `0x1000` / `0x1004` 时不会走该函数。
pub fn percent_from_millivolts(millivolts: u16) -> f64 {
    const CURVE: [(u16, f64); 7] = [
        (2800, 0.0),
        (3000, 5.0),
        (3200, 15.0),
        (3400, 30.0),
        (3600, 55.0),
        (3800, 80.0),
        (4000, 100.0),
    ];

    if millivolts <= CURVE[0].0 {
        return CURVE[0].1;
    }
    for pair in CURVE.windows(2) {
        let (low_mv, low_percent) = pair[0];
        let (high_mv, high_percent) = pair[1];
        if millivolts <= high_mv {
            let span = f64::from(high_mv - low_mv);
            let ratio = f64::from(millivolts - low_mv) / span;
            let percent = low_percent + (high_percent - low_percent) * ratio;
            return (percent * 10.0).round() / 10.0;
        }
    }
    CURVE[CURVE.len() - 1].1
}

// ---------------------------------------------------------------- 通道抽象

/// HID++ 请求通道；真实实现是 [`Link`]，测试使用脚本化的假通道。
pub trait Channel {
    /// 向 `device_index` 的 `feature_index` 发送 `function` 请求并返回参数区。
    fn request(
        &self,
        device_index: u8,
        feature_index: u8,
        function: u8,
        params: &[u8],
    ) -> Result<Vec<u8>, HidppError>;

    /// Root 特性查询：把 feature id 解析为设备上的 feature index。
    fn feature_index(&self, device_index: u8, feature: u16) -> Result<Option<u8>, HidppError> {
        let params = self.request(
            device_index,
            FEATURE_ROOT as u8,
            0x0,
            &feature.to_be_bytes(),
        )?;
        Ok(parse_feature_index(&params))
    }
}

/// 依次尝试 Unified Battery / Battery Status / Battery Voltage，返回第一个可用读数。
pub fn read_battery(
    channel: &dyn Channel,
    device_index: u8,
) -> Result<Option<BatteryReading>, HidppError> {
    for feature in [
        FEATURE_UNIFIED_BATTERY,
        FEATURE_BATTERY_STATUS,
        FEATURE_BATTERY_VOLTAGE,
    ] {
        let Some(feature_index) = channel.feature_index(device_index, feature)? else {
            continue;
        };
        let function = if feature == FEATURE_UNIFIED_BATTERY {
            0x1 // get_status
        } else {
            0x0 // get_battery_level_status / get_voltage
        };
        let params = channel.request(device_index, feature_index, function, &[])?;
        if let Some(reading) = parse_battery_reply(feature, &params) {
            return Ok(Some(reading));
        }
    }
    Ok(None)
}

/// 读取 Device Name（0x0005）：先取长度，再分块取 UTF-8 字节。
///
/// 任何一步失败都返回 `None`，由调用方使用回退名称。
pub fn read_device_name(channel: &dyn Channel, device_index: u8) -> Option<String> {
    let feature_index = channel
        .feature_index(device_index, FEATURE_DEVICE_NAME)
        .ok()??;
    let count = channel
        .request(device_index, feature_index, 0x0, &[])
        .ok()?;
    let length = *count.first()? as usize;
    if length == 0 || length > 64 {
        return None;
    }

    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        let chunk = channel
            .request(device_index, feature_index, 0x1, &[bytes.len() as u8])
            .ok()?;
        let take = (length - bytes.len()).min(chunk.len().min(16));
        if take == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..take]);
    }

    let name = String::from_utf8_lossy(&bytes)
        .trim_matches(char::from(0))
        .trim()
        .to_string();
    (!name.is_empty()).then_some(name)
}

// ---------------------------------------------------------------- 传输实现

/// hidapi 句柄的抽象，便于用脚本化实现测试超时与迟到响应。
pub trait Transport {
    fn write_report(&self, data: &[u8]) -> Result<usize, String>;
    fn read_timeout(&self, buffer: &mut [u8], timeout_ms: i32) -> Result<usize, String>;
}

impl Transport for HidDevice {
    fn write_report(&self, data: &[u8]) -> Result<usize, String> {
        HidDevice::write(self, data).map_err(|error| error.to_string())
    }

    fn read_timeout(&self, buffer: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        HidDevice::read_timeout(self, buffer, timeout_ms).map_err(|error| error.to_string())
    }
}

/// 一个 HID++ 端点的长短报文通道。
pub struct Link<T: Transport = HidDevice> {
    short: Option<T>,
    long: T,
}

impl Link<HidDevice> {
    /// 按枚举到的路径打开长短报文集合。
    pub fn open(api: &HidApi, endpoint: &Endpoint) -> Result<Self, String> {
        let long = api
            .open_path(&endpoint.long)
            .map_err(|error| format!("打开 HID++ 长报文集合失败：{error}"))?;
        let short = endpoint
            .short
            .as_ref()
            .and_then(|path| api.open_path(path).ok());
        Ok(Self { short, long })
    }
}

impl<T: Transport> Channel for Link<T> {
    fn request(
        &self,
        device_index: u8,
        feature_index: u8,
        function: u8,
        params: &[u8],
    ) -> Result<Vec<u8>, HidppError> {
        let expected_function = (function << 4) | SOFTWARE_ID;
        let request = build_request(device_index, feature_index, function, params);
        let mut buffer = [0u8; 64];

        // 丢弃上一次请求超时后才到达的响应，避免把迟到的 Root 查询结果误认成本次响应。
        for transport in self.short.iter().chain(std::iter::once(&self.long)) {
            for _ in 0..64 {
                match transport.read_timeout(&mut buffer, 0) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        }

        self.long
            .write_report(&request)
            .map_err(HidppError::Transport)?;

        let deadline = Instant::now() + REQUEST_TIMEOUT;
        loop {
            if let Some(short) = &self.short {
                loop {
                    match short.read_timeout(&mut buffer, 0) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            if let Some(result) = interpret(
                                &buffer[..read],
                                device_index,
                                feature_index,
                                expected_function,
                            ) {
                                return result;
                            }
                        }
                    }
                }
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(HidppError::Timeout);
            }
            let slice = remaining.min(Duration::from_millis(10)).as_millis().max(1) as i32;
            match self.long.read_timeout(&mut buffer, slice) {
                Ok(0) => {}
                Ok(read) => {
                    if let Some(result) = interpret(
                        &buffer[..read],
                        device_index,
                        feature_index,
                        expected_function,
                    ) {
                        return result;
                    }
                }
                Err(error) => return Err(HidppError::Transport(error)),
            }
        }
    }
}

fn interpret(
    frame: &[u8],
    device_index: u8,
    feature_index: u8,
    expected_function: u8,
) -> Option<Result<Vec<u8>, HidppError>> {
    let function = expected_function >> 4;
    match parse_reply(frame, device_index, feature_index, function) {
        Reply::Unrelated => None,
        Reply::ProtocolError(code) => Some(Err(HidppError::Protocol(code))),
        Reply::Parameters(params) => Some(Ok(params.to_vec())),
    }
}

// ---------------------------------------------------------------- 设备枚举

/// 一个 HID 顶层集合（`DeviceInfo` 的纯数据视图）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub pid: u16,
    pub interface: i32,
    pub product: String,
    pub usage_page: u16,
    pub usage: u16,
    pub path: String,
}

/// 一个 HID++ 端点（接收器或直连设备）。
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub pid: u16,
    pub interface: i32,
    pub product: String,
    /// 同型号接收器插了多个时的序号，从 1 开始。
    pub copy: usize,
    short: Option<CString>,
    long: CString,
}

/// 已知接收器 PID（Unifying / Nano / Lightspeed / Bolt 的常见型号）。
const RECEIVER_PIDS: [u16; 23] = [
    0xC517, 0xC518, 0xC51A, 0xC51B, 0xC521, 0xC525, 0xC526, 0xC52B, 0xC52E, 0xC52F, 0xC531, 0xC532,
    0xC534, 0xC537, 0xC539, 0xC53A, 0xC53D, 0xC53F, 0xC541, 0xC545, 0xC547, 0xC548, 0xC54D,
];

/// 枚举当前系统中的 Logitech HID++ 端点。
pub fn endpoints(api: &HidApi) -> Vec<Endpoint> {
    group_collections(
        api.device_list()
            .filter(|device| device.vendor_id() == LOGITECH_VENDOR_ID)
            .map(|device| Collection {
                pid: device.product_id(),
                interface: device.interface_number(),
                product: device
                    .product_string()
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                usage_page: device.usage_page(),
                usage: device.usage(),
                path: device.path().to_string_lossy().into_owned(),
            }),
    )
}

/// 纯函数：把 HID 集合按「pid + 接口 + USB 实例」分组，只保留可发送长报文的厂商页集合。
pub fn group_collections(collections: impl IntoIterator<Item = Collection>) -> Vec<Endpoint> {
    struct Partial {
        pid: u16,
        interface: i32,
        instance: String,
        product: String,
        short: Option<String>,
        long: Option<String>,
    }

    let mut groups: Vec<Partial> = Vec::new();
    for collection in collections
        .into_iter()
        .filter(|collection| collection.usage_page >= 0xFF00)
    {
        let instance = usb_instance(&collection.path);
        let position = match groups.iter().position(|group| {
            group.pid == collection.pid
                && group.interface == collection.interface
                && group.instance == instance
        }) {
            Some(position) => position,
            None => {
                groups.push(Partial {
                    pid: collection.pid,
                    interface: collection.interface,
                    instance,
                    product: collection.product,
                    short: None,
                    long: None,
                });
                groups.len() - 1
            }
        };
        match collection.usage & 0xFF {
            0x01 => groups[position].short = Some(collection.path),
            0x02 => groups[position].long = Some(collection.path),
            _ => {}
        }
    }

    // 按 pid / 接口 / 实例排序，保证同型号多个接收器的序号稳定。
    groups.sort_by(|left, right| {
        (left.pid, left.interface, &left.instance).cmp(&(
            right.pid,
            right.interface,
            &right.instance,
        ))
    });

    let mut endpoints = Vec::new();
    for group in groups {
        let Some(long) = group.long else {
            continue; // 没有长报文集合就无法使用 HID++ 2.0。
        };
        let Ok(long) = CString::new(long) else {
            continue;
        };
        let short = group.short.and_then(|path| CString::new(path).ok());
        let copy = 1 + endpoints
            .iter()
            .filter(|endpoint: &&Endpoint| {
                endpoint.pid == group.pid && endpoint.interface == group.interface
            })
            .count();
        endpoints.push(Endpoint {
            pid: group.pid,
            interface: group.interface,
            product: group.product,
            copy,
            short,
            long,
        });
    }
    endpoints
}

/// 从 HID 路径提取 USB 实例：同一接口的短/长集合只有最后一段不同。
fn usb_instance(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    match lower.split('#').nth(2).and_then(|id| id.rsplit_once('&')) {
        Some((instance, _)) => instance.to_string(),
        None => String::new(),
    }
}

fn is_receiver(endpoint: &Endpoint) -> bool {
    RECEIVER_PIDS.contains(&endpoint.pid)
        || endpoint.product.to_ascii_lowercase().contains("receiver")
        || endpoint.product.to_ascii_lowercase().contains("接收器")
}

// ---------------------------------------------------------------- 扫描与合并

/// 跨轮次的设备身份缓存：设备休眠时仍能保留清单条目，但不会为未知索引创建幽灵设备。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    name: String,
    kind: String,
}

static IDENTITIES: OnceLock<Mutex<HashMap<String, Identity>>> = OnceLock::new();

fn identities() -> &'static Mutex<HashMap<String, Identity>> {
    IDENTITIES.get_or_init(|| Mutex::new(HashMap::new()))
}

struct ScanOutcome {
    devices: Vec<PeripheralInfo>,
    warnings: Vec<String>,
}

/// 采集 Logitech HID++ 设备。失败只作为告警，不影响平台外设采集。
pub fn collect() -> Section<PeripheralScan> {
    // macOS：hidapi 的 `HidApi::new` 会走 `IOHIDManager` / `CFRunLoopAddSource`，
    // 在 tokio 阻塞线程上触发 EXC_BREAKPOINT（SIGTRAP）导致应用闪退，因此在最前面早返回。
    // 蓝牙设备电量仍由 `system_profiler` 提供；Windows 保持原有 HID++ 逻辑。
    if hidpp_disabled_on_platform() {
        return Section {
            data: None,
            failed: false,
            warnings: Vec::new(),
        };
    }

    match scan() {
        Ok(outcome) => Section {
            data: Some(PeripheralScan {
                devices: outcome.devices,
                hidden_device_count: 0,
            }),
            failed: false,
            warnings: outcome.warnings,
        },
        Err(warning) => Section {
            data: None,
            failed: false,
            warnings: vec![warning],
        },
    }
}

/// 当前平台是否禁用 HID++ 扫描。
///
/// macOS 禁用：hidapi 的 `HidApi::new` 在后台阻塞线程会触发 IOHIDManager 系统级崩溃
/// （EXC_BREAKPOINT / SIGTRAP）。Windows 保持启用。
#[cfg(target_os = "macos")]
fn hidpp_disabled_on_platform() -> bool {
    log_macos_disabled_once();
    true
}

#[cfg(not(target_os = "macos"))]
fn hidpp_disabled_on_platform() -> bool {
    false
}

/// macOS 首次进入 HID++ 采集时输出一次说明，避免每轮轮询重复刷屏。
#[cfg(target_os = "macos")]
fn log_macos_disabled_once() {
    static NOTICE: OnceLock<()> = OnceLock::new();
    NOTICE.get_or_init(|| {
        eprintln!(
            "macOS 暂时禁用 HID++ 2.4G 扫描：hidapi/IOHIDManager 在后台线程可能触发 SIGTRAP 闪退；\
             蓝牙电量仍由 system_profiler 提供，Windows 不受影响。"
        );
    });
}

fn scan() -> Result<ScanOutcome, String> {
    let api = HidApi::new().map_err(|error| format!("HID++ 电量读取不可用：{error}"))?;
    let mut known = identities().lock().clone();
    let mut outcome = ScanOutcome {
        devices: Vec::new(),
        warnings: Vec::new(),
    };
    let now = now_ms();

    for endpoint in endpoints(&api) {
        let receiver = is_receiver(&endpoint);
        let link = match Link::open(&api, &endpoint) {
            Ok(link) => link,
            Err(error) => {
                outcome.warnings.push(format!(
                    "无法打开 Logitech HID++ 设备「{}」：{error}",
                    endpoint.product
                ));
                continue;
            }
        };

        let indexes: Vec<u8> = if receiver {
            RECEIVER_INDEXES.collect()
        } else {
            vec![DEVICE_INDEX_DIRECT]
        };
        for index in indexes {
            if let Some(device) = probe(&link, &endpoint, index, receiver, &mut known, now) {
                outcome.devices.push(device);
            }
        }
    }

    *identities().lock() = known;
    Ok(outcome)
}

fn probe(
    channel: &dyn Channel,
    endpoint: &Endpoint,
    index: u8,
    via_receiver: bool,
    known: &mut HashMap<String, Identity>,
    now: i64,
) -> Option<PeripheralInfo> {
    let key = device_key(endpoint, index);

    match read_battery(channel, index) {
        Ok(Some(reading)) => {
            let name = read_device_name(channel, index).unwrap_or_else(|| {
                known
                    .get(&key)
                    .map(|identity| identity.name.clone())
                    .unwrap_or_else(|| fallback_name(endpoint, via_receiver))
            });
            let kind = known
                .get(&key)
                .filter(|identity| identity.name == name)
                .map(|identity| identity.kind.clone())
                .unwrap_or_else(|| kind_from_name(&name).to_string());
            known.insert(
                key.clone(),
                Identity {
                    name: name.clone(),
                    kind: kind.clone(),
                },
            );
            Some(build_device(
                key,
                name,
                kind,
                Some(battery_info(reading, now)),
            ))
        }
        // 没有电量特性：不作为 2.4G 设备上报。
        Ok(None) => None,
        // 空槽位。
        Err(HidppError::Protocol(ERROR_UNKNOWN_DEVICE)) => None,
        // 超时 / 传输失败：只回显已知设备（本轮无电量），未知索引不创建幽灵设备。
        Err(_) => known
            .get(&key)
            .map(|identity| build_device(key, identity.name.clone(), identity.kind.clone(), None)),
    }
}

fn device_key(endpoint: &Endpoint, index: u8) -> String {
    format!(
        "logi:{:04x}:{}:{}:{:02x}",
        endpoint.pid, endpoint.interface, endpoint.copy, index
    )
}

fn fallback_name(endpoint: &Endpoint, via_receiver: bool) -> String {
    if via_receiver {
        "Logitech 无线设备".to_string()
    } else if endpoint.product.is_empty() {
        "Logitech 设备".to_string()
    } else {
        endpoint.product.clone()
    }
}

fn build_device(
    id: String,
    name: String,
    kind: String,
    battery: Option<BatteryInfo>,
) -> PeripheralInfo {
    PeripheralInfo {
        id,
        name,
        kind,
        connection: ConnectionInfo {
            kind: "wireless_24g".to_string(),
            evidence: "hidpp".to_string(),
            confidence: "high".to_string(),
        },
        vendor: Some("Logitech".to_string()),
        model: None,
        serial: None,
        connected: true,
        battery,
    }
}

fn battery_info(reading: BatteryReading, now: i64) -> BatteryInfo {
    BatteryInfo {
        percent: Some(reading.percent),
        charging: reading.charging,
        source: "hidpp".to_string(),
        updated_at: Some(now),
        stale: false,
    }
}

fn kind_from_name(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.contains("keyboard") || lower.contains("键盘") {
        "keyboard"
    } else if lower.contains("mouse") || lower.contains("鼠标") {
        "mouse"
    } else if ["mx master", "mx anywhere", "g502", "g pro", "m720", "m590"]
        .iter()
        .any(|model| lower.contains(model))
    {
        // HID++ 设备名通常只包含型号，补充几个常见型号关键字。
        "mouse"
    } else if ["mx keys", "craft", "k380", "g915", "g913"]
        .iter()
        .any(|model| lower.contains(model))
    {
        "keyboard"
    } else if lower.contains("airpods")
        || lower.contains("headset")
        || lower.contains("headphone")
        || lower.contains("耳机")
    {
        "headset"
    } else if lower.contains("speaker") || lower.contains("audio") || lower.contains("音箱") {
        "speaker"
    } else if lower.contains("display") || lower.contains("monitor") || lower.contains("显示器")
    {
        "display"
    } else if lower.contains("gamepad") || lower.contains("controller") || lower.contains("手柄")
    {
        "gamepad"
    } else {
        "other"
    }
}

/// 把 HID++ 设备并入系统外设清单。
///
/// 合并优先级：
/// 1. 同名设备（非蓝牙）直接升级连接方式与电量；
/// 2. 未被占用的 Logitech USB 接收器条目升级为实际设备（改名），避免同一接收器重复出现；
/// 3. 其余情况追加新条目。
pub fn merge_into(scan: &mut PeripheralScan, devices: Vec<PeripheralInfo>) {
    let mut used_receivers: std::collections::HashSet<usize> = std::collections::HashSet::new();

    for device in devices {
        let normalized = normalize_name(&device.name);

        if let Some(position) = scan.devices.iter().position(|existing| {
            existing.connection.kind != "bluetooth" && normalize_name(&existing.name) == normalized
        }) {
            upgrade(&mut scan.devices[position], &device);
            continue;
        }

        let receiver = scan
            .devices
            .iter()
            .enumerate()
            .find_map(|(position, existing)| {
                (!used_receivers.contains(&position)
                    && existing.connection.kind == "usb"
                    && is_receiver_like(existing)
                    && vendor_allows_logitech(existing))
                .then_some(position)
            });

        match receiver {
            Some(position) => {
                used_receivers.insert(position);
                let target = &mut scan.devices[position];
                // 保留系统枚举的稳定 id 与序列号，只替换展示信息与连接证据。
                target.name = device.name.clone();
                target.kind = device.kind.clone();
                upgrade(target, &device);
            }
            None => scan.devices.push(device),
        }
    }
}

fn upgrade(target: &mut PeripheralInfo, source: &PeripheralInfo) {
    target.connection = source.connection.clone();
    target.vendor = source
        .vendor
        .clone()
        .or_else(|| target.vendor.clone())
        .or(Some("Logitech".to_string()));
    if target.kind == "other" {
        target.kind = source.kind.clone();
    }
    if let Some(battery) = &source.battery {
        target.battery = Some(battery.clone());
    }
    target.connected = true;
}

fn normalize_name(name: &str) -> String {
    name.trim().to_lowercase()
}

fn is_receiver_like(device: &PeripheralInfo) -> bool {
    let name = device.name.to_lowercase();
    [
        "receiver",
        "unifying",
        "bolt",
        "lightspeed",
        "dongle",
        "nano",
        "接收器",
    ]
    .iter()
    .any(|keyword| name.contains(keyword))
}

fn vendor_allows_logitech(device: &PeripheralInfo) -> bool {
    match device.vendor.as_deref() {
        Some(vendor) => vendor.to_lowercase().contains("logitech"),
        // 系统未给出厂商时，同名接收器大概率就是 Logitech；非 Logitech 厂商则拒绝升级。
        None => true,
    }
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::devices::model::ConnectionInfo;

    /// macOS 回归防护：`collect` 必须直接返回空段，不创建 `HidApi`（否则会触发 IOHIDManager 闪退）。
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_collect_skips_hidapi_and_returns_empty() {
        let section = collect();
        assert!(section.data.is_none());
        assert!(!section.failed);
        assert!(section.warnings.is_empty());
    }

    #[test]
    fn builds_long_request_frame() {
        let frame = build_request(1, 0x05, 0x1, &[0x10, 0x04]);
        assert_eq!(frame[0], REPORT_LONG);
        assert_eq!(frame[1], 1);
        assert_eq!(frame[2], 0x05);
        assert_eq!(frame[3], 0x1B);
        assert_eq!(&frame[4..6], &[0x10, 0x04]);
        assert!(frame[6..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn parses_matching_reply_and_ignores_others() {
        let frame = [
            REPORT_LONG,
            0x02,
            0x05,
            0x1B,
            72,
            0,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        match parse_reply(&frame, 0x02, 0x05, 0x1) {
            Reply::Parameters(params) => {
                assert_eq!(params[0], 72);
                assert_eq!(params[2], 1);
            }
            other => panic!("unexpected reply: {other:?}"),
        }

        assert_eq!(parse_reply(&frame, 0x03, 0x05, 0x1), Reply::Unrelated);
        assert_eq!(parse_reply(&frame, 0x02, 0x06, 0x1), Reply::Unrelated);
        assert_eq!(parse_reply(&frame, 0x02, 0x05, 0x2), Reply::Unrelated);
        assert_eq!(
            parse_reply(&[0x00, 0x02], 0x02, 0x05, 0x1),
            Reply::Unrelated
        );
    }

    #[test]
    fn parses_protocol_error_reply() {
        let frame = [REPORT_LONG, 0x02, 0xFF, 0x05, 0x1B, ERROR_UNKNOWN_DEVICE];
        assert_eq!(
            parse_reply(&frame, 0x02, 0x05, 0x1),
            Reply::ProtocolError(ERROR_UNKNOWN_DEVICE)
        );

        let receiver_error = [REPORT_SHORT, 0x03, 0x8F, 0x05, 0x0B, ERROR_UNKNOWN_DEVICE];
        assert_eq!(
            parse_reply(&receiver_error, 0x03, 0x05, 0x0),
            Reply::ProtocolError(ERROR_UNKNOWN_DEVICE)
        );
    }

    #[test]
    fn parses_feature_index() {
        assert_eq!(parse_feature_index(&[6, 0, 0]), Some(6));
        assert_eq!(parse_feature_index(&[0, 0, 0]), None);
        assert_eq!(parse_feature_index(&[]), None);
    }

    #[test]
    fn parses_unified_battery_percent_and_charging() {
        let reading = parse_battery_reply(FEATURE_UNIFIED_BATTERY, &[72, 0, 1]).expect("reading");
        assert_eq!(reading.percent, 72.0);
        assert!(reading.charging);
        assert_eq!(reading.millivolts, None);
        assert_eq!(reading.feature, FEATURE_UNIFIED_BATTERY);

        let discharging = parse_battery_reply(FEATURE_UNIFIED_BATTERY, &[72, 0, 0]).unwrap();
        assert!(!discharging.charging);
    }

    #[test]
    fn parses_battery_status_and_rejects_invalid_percent() {
        let charging = parse_battery_reply(FEATURE_BATTERY_STATUS, &[55, 0, 4]).unwrap();
        assert_eq!(charging.percent, 55.0);
        assert!(charging.charging);

        assert!(parse_battery_reply(FEATURE_BATTERY_STATUS, &[101, 0, 0]).is_none());
        assert!(parse_battery_reply(FEATURE_BATTERY_STATUS, &[]).is_none());
    }

    #[test]
    fn parses_battery_voltage_and_charging_bit() {
        let reading = parse_battery_reply(FEATURE_BATTERY_VOLTAGE, &[0x0E, 0x10, 0x80]).unwrap();
        assert_eq!(reading.millivolts, Some(3600));
        assert!(reading.charging);
        assert_eq!(reading.percent, 55.0);
        assert_eq!(reading.feature, FEATURE_BATTERY_VOLTAGE);

        assert!(parse_battery_reply(FEATURE_BATTERY_VOLTAGE, &[0x0E]).is_none());
        assert!(parse_battery_reply(FEATURE_BATTERY_VOLTAGE, &[0x00, 0x00]).is_none());
    }

    #[test]
    fn voltage_curve_is_clamped_and_monotonic() {
        assert_eq!(percent_from_millivolts(2500), 0.0);
        assert_eq!(percent_from_millivolts(4000), 100.0);
        assert_eq!(percent_from_millivolts(5000), 100.0);
        assert!(percent_from_millivolts(3500) < percent_from_millivolts(3700));
    }

    #[test]
    fn unknown_feature_reply_is_none() {
        assert!(parse_battery_reply(0x1F20, &[0x0F, 0xA0, 0x01]).is_none());
    }

    #[test]
    fn groups_short_and_long_collections_by_interface() {
        let endpoint = group_collections([
            collection(0xC52B, 2, 0xFF00, 0x0001, "short"),
            collection(0xC52B, 2, 0xFF00, 0x0002, "long"),
        ]);
        assert_eq!(endpoint.len(), 1);
        assert_eq!(endpoint[0].pid, 0xC52B);
        assert_eq!(endpoint[0].interface, 2);
        assert_eq!(endpoint[0].copy, 1);
        assert_eq!(
            endpoint[0]
                .short
                .as_ref()
                .map(|path| path.to_str().unwrap()),
            Some("short")
        );
        assert_eq!(endpoint[0].long.to_str().unwrap(), "long");
    }

    #[test]
    fn ignores_standard_hid_pages_and_long_only_without_usage() {
        assert!(group_collections([
            collection(0x0AB5, 0, 0x0001, 0x0002, "mouse"),
            collection(0x0AB5, 0, 0x000C, 0x0001, "consumer"),
        ])
        .is_empty());

        assert!(group_collections([collection(0x0AB5, 3, 0xFF43, 0x0001, "short")]).is_empty());
    }

    #[test]
    fn keeps_long_only_vendor_collection() {
        let endpoints = group_collections([collection(0x0AB5, 3, 0xFF43, 0x0202, "long")]);
        assert_eq!(endpoints.len(), 1);
        assert!(endpoints[0].short.is_none());
    }

    #[test]
    fn numbers_receivers_of_the_same_model() {
        let endpoints = group_collections([
            collection(
                0xC547,
                2,
                0xFF00,
                0x0002,
                r"\\?\HID#VID_046D&PID_C547&MI_02&Col02#8&a1&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}",
            ),
            collection(
                0xC547,
                2,
                0xFF00,
                0x0002,
                r"\\?\HID#VID_046D&PID_C547&MI_02&Col02#8&b1&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}",
            ),
        ]);
        assert_eq!(endpoints.len(), 2);
        assert_eq!(endpoints.iter().map(|e| e.copy).collect::<Vec<_>>(), [1, 2]);
    }

    fn collection(pid: u16, interface: i32, page: u16, usage: u16, path: &str) -> Collection {
        Collection {
            pid,
            interface,
            product: "USB Receiver".to_string(),
            usage_page: page,
            usage,
            path: path.to_string(),
        }
    }

    /// 脚本化的 HID++ 通道：feature 表 + 每个 (featureIndex, function) 的固定响应。
    struct FakeChannel {
        features: HashMap<u16, u8>,
        replies: HashMap<(u8, u8), Result<Vec<u8>, HidppError>>,
    }

    impl FakeChannel {
        fn new(features: &[(u16, u8)]) -> Self {
            Self {
                features: features.iter().copied().collect(),
                replies: HashMap::new(),
            }
        }

        fn reply(
            mut self,
            feature_index: u8,
            function: u8,
            reply: Result<Vec<u8>, HidppError>,
        ) -> Self {
            self.replies.insert((feature_index, function), reply);
            self
        }
    }

    impl Channel for FakeChannel {
        fn request(
            &self,
            _device_index: u8,
            feature_index: u8,
            function: u8,
            params: &[u8],
        ) -> Result<Vec<u8>, HidppError> {
            if feature_index == 0 {
                let feature = u16::from_be_bytes([params[0], params[1]]);
                let mut reply = vec![0u8; 16];
                reply[0] = self.features.get(&feature).copied().unwrap_or(0);
                return Ok(reply);
            }
            self.replies
                .get(&(feature_index, function))
                .cloned()
                .unwrap_or(Err(HidppError::Timeout))
        }
    }

    #[test]
    fn reads_unified_battery_before_other_features() {
        let channel =
            FakeChannel::new(&[(FEATURE_UNIFIED_BATTERY, 5), (FEATURE_BATTERY_VOLTAGE, 6)]).reply(
                5,
                1,
                Ok(vec![72, 0, 1]),
            );

        let reading = read_battery(&channel, 1).unwrap().expect("battery");
        assert_eq!(reading.feature, FEATURE_UNIFIED_BATTERY);
        assert_eq!(reading.percent, 72.0);
        assert!(reading.charging);
    }

    #[test]
    fn falls_back_to_battery_status_then_voltage() {
        let status =
            FakeChannel::new(&[(FEATURE_BATTERY_STATUS, 4)]).reply(4, 0, Ok(vec![55, 0, 0]));
        let reading = read_battery(&status, 1).unwrap().expect("battery");
        assert_eq!(reading.feature, FEATURE_BATTERY_STATUS);
        assert_eq!(reading.percent, 55.0);

        let voltage = FakeChannel::new(&[(FEATURE_BATTERY_VOLTAGE, 3)]).reply(
            3,
            0,
            Ok(vec![0x0E, 0x10, 0x80]),
        );
        let reading = read_battery(&voltage, 1).unwrap().expect("battery");
        assert_eq!(reading.feature, FEATURE_BATTERY_VOLTAGE);
        assert_eq!(reading.millivolts, Some(3600));
    }

    #[test]
    fn device_without_battery_features_returns_none() {
        let channel = FakeChannel::new(&[]);
        assert_eq!(read_battery(&channel, 1).unwrap(), None);
    }

    #[test]
    fn silent_device_times_out() {
        let channel =
            FakeChannel::new(&[(FEATURE_UNIFIED_BATTERY, 5)]).reply(5, 1, Err(HidppError::Timeout));
        assert_eq!(read_battery(&channel, 1), Err(HidppError::Timeout));
    }

    #[test]
    fn reads_chunked_device_name() {
        let channel = FakeChannel::new(&[(FEATURE_DEVICE_NAME, 7)])
            .reply(7, 0, Ok(vec![5]))
            .reply(7, 1, Ok(b"MX Ma".to_vec()));
        assert_eq!(read_device_name(&channel, 1).as_deref(), Some("MX Ma"));
    }

    #[test]
    fn device_name_missing_returns_none() {
        let channel = FakeChannel::new(&[]);
        assert!(read_device_name(&channel, 1).is_none());
    }

    #[test]
    fn probe_reports_percent_device_with_high_confidence() {
        let channel = FakeChannel::new(&[(FEATURE_UNIFIED_BATTERY, 5), (FEATURE_DEVICE_NAME, 7)])
            .reply(5, 1, Ok(vec![64, 0, 0]))
            .reply(7, 0, Ok(vec![11]))
            .reply(7, 1, Ok(b"MX Master 3".to_vec()));

        let mut known = HashMap::new();
        let device = probe(
            &channel,
            &endpoint(0xC52B),
            1,
            true,
            &mut known,
            1_700_000_000_000,
        )
        .expect("device");
        assert_eq!(device.name, "MX Master 3");
        assert_eq!(device.kind, "mouse");
        assert_eq!(device.connection.kind, "wireless_24g");
        assert_eq!(device.connection.evidence, "hidpp");
        assert_eq!(device.connection.confidence, "high");
        assert_eq!(device.vendor.as_deref(), Some("Logitech"));
        let battery = device.battery.expect("battery");
        assert_eq!(battery.percent, Some(64.0));
        assert_eq!(battery.source, "hidpp");
        assert!(!battery.stale);
        assert!(known.contains_key(&device.id));
    }

    #[test]
    fn probe_skips_empty_slot_and_unknown_silent_index() {
        let empty = FakeChannel::new(&[(FEATURE_UNIFIED_BATTERY, 5)]).reply(
            5,
            1,
            Err(HidppError::Protocol(ERROR_UNKNOWN_DEVICE)),
        );
        let mut known = HashMap::new();
        assert!(probe(&empty, &endpoint(0xC52B), 2, true, &mut known, 0).is_none());

        let silent = FakeChannel::new(&[(FEATURE_UNIFIED_BATTERY, 5)]);
        assert!(probe(&silent, &endpoint(0xC52B), 3, true, &mut known, 0).is_none());
    }

    #[test]
    fn probe_keeps_known_device_without_battery_when_asleep() {
        let mut known = HashMap::new();
        let key = device_key(&endpoint(0xC52B), 1);
        known.insert(
            key,
            Identity {
                name: "MX Keys".to_string(),
                kind: "keyboard".to_string(),
            },
        );

        let silent = FakeChannel::new(&[(FEATURE_UNIFIED_BATTERY, 5)]);
        let device =
            probe(&silent, &endpoint(0xC52B), 1, true, &mut known, 0).expect("known device");
        assert_eq!(device.name, "MX Keys");
        assert!(device.battery.is_none());
        assert_eq!(device.connection.kind, "wireless_24g");
    }

    fn endpoint(pid: u16) -> Endpoint {
        Endpoint {
            pid,
            interface: 2,
            product: "USB Receiver".to_string(),
            copy: 1,
            short: None,
            long: CString::new("long").unwrap(),
        }
    }

    fn system_device(id: &str, name: &str, kind: &str, vendor: Option<&str>) -> PeripheralInfo {
        PeripheralInfo {
            id: id.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            connection: ConnectionInfo {
                kind: "usb".to_string(),
                evidence: "system".to_string(),
                confidence: "high".to_string(),
            },
            vendor: vendor.map(str::to_string),
            connected: true,
            ..PeripheralInfo::default()
        }
    }

    fn hidpp_device(name: &str, kind: &str, percent: f64) -> PeripheralInfo {
        PeripheralInfo {
            id: "logi:0000:2:1:01".to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            connection: ConnectionInfo {
                kind: "wireless_24g".to_string(),
                evidence: "hidpp".to_string(),
                confidence: "high".to_string(),
            },
            vendor: Some("Logitech".to_string()),
            connected: true,
            battery: Some(BatteryInfo {
                percent: Some(percent),
                charging: false,
                source: "hidpp".to_string(),
                updated_at: Some(1),
                stale: false,
            }),
            ..PeripheralInfo::default()
        }
    }

    #[test]
    fn merge_upgrades_same_named_usb_device() {
        let mut scan = PeripheralScan {
            devices: vec![system_device(
                "id-1",
                "MX Master 3",
                "mouse",
                Some("Logitech"),
            )],
            hidden_device_count: 0,
        };
        merge_into(&mut scan, vec![hidpp_device("MX Master 3", "mouse", 80.0)]);

        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "id-1");
        assert_eq!(device.connection.kind, "wireless_24g");
        assert_eq!(device.connection.evidence, "hidpp");
        assert_eq!(
            device.battery.as_ref().and_then(|battery| battery.percent),
            Some(80.0)
        );
    }

    #[test]
    fn merge_upgrades_receiver_entry_and_keeps_id() {
        let mut scan = PeripheralScan {
            devices: vec![system_device(
                "SN-RX",
                "USB Receiver",
                "other",
                Some("Logitech"),
            )],
            hidden_device_count: 0,
        };
        merge_into(&mut scan, vec![hidpp_device("MX Keys", "keyboard", 70.0)]);

        assert_eq!(scan.devices.len(), 1);
        let device = &scan.devices[0];
        assert_eq!(device.id, "SN-RX");
        assert_eq!(device.name, "MX Keys");
        assert_eq!(device.kind, "keyboard");
        assert_eq!(device.connection.kind, "wireless_24g");
    }

    #[test]
    fn merge_does_not_hijack_unrelated_or_bluetooth_devices() {
        let mut scan = PeripheralScan {
            devices: vec![
                system_device("cam-1", "Logitech BRIO", "other", Some("Logitech")),
                system_device("kb-1", "MX Keys", "keyboard", Some("Logitech")),
            ],
            hidden_device_count: 0,
        };
        scan.devices[1].connection.kind = "bluetooth".to_string();

        merge_into(&mut scan, vec![hidpp_device("MX Keys", "keyboard", 70.0)]);

        // 蓝牙同名设备不被升级；没有接收器条目时追加新条目。
        assert_eq!(scan.devices.len(), 3);
        assert_eq!(scan.devices[1].connection.kind, "bluetooth");
        assert_eq!(scan.devices[2].connection.kind, "wireless_24g");
        assert_eq!(scan.devices[0].name, "Logitech BRIO");
    }

    #[test]
    fn merge_appends_when_no_candidate_exists() {
        let mut scan = PeripheralScan::default();
        merge_into(&mut scan, vec![hidpp_device("MX Master 3", "mouse", 90.0)]);
        assert_eq!(scan.devices.len(), 1);
        assert_eq!(scan.devices[0].connection.confidence, "high");
    }

    #[test]
    fn fallback_name_depends_on_connection_type() {
        assert_eq!(fallback_name(&endpoint(0xC52B), true), "Logitech 无线设备");
        assert_eq!(fallback_name(&endpoint(0x0AB5), false), "USB Receiver");
    }
}
