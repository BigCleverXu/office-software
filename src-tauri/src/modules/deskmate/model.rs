//! 「同桌」模块的数据契约（DTO）。
//!
//! 与 `src/shared/deskmate.ts` 中的 TypeScript 类型同构：字段名统一 camelCase，
//! 枚举值统一小写。本文件不含任何平台相关代码，Linux CI 也能编译。

/// 采集来源类别：整块显示器 / 单个窗口 / 自定义区域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeskMateSourceKind {
    Monitor,
    Window,
    Region,
}

/// 采集区域（屏幕坐标系）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// 当前选择的采集来源：区域裁剪仅对 `Monitor` / `Window` 有意义。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateSource {
    pub kind: DeskMateSourceKind,
    /// 显示器 id 或窗口 id。
    pub id: String,
    /// 展示名，如「内建显示器」或「Safari — 文档」。
    pub label: String,
    /// 自定义裁剪区域，整屏采集为 null。
    pub region: Option<DeskMateRegion>,
}

/// 可采集的显示器。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateMonitor {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
    pub scale_factor: f32,
}

/// 可采集的窗口。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateWindow {
    pub id: String,
    pub app_name: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
}

/// 一次枚举得到的全部采集来源。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateSources {
    pub monitors: Vec<DeskMateMonitor>,
    pub windows: Vec<DeskMateWindow>,
}

/// 采集参数。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureConfig {
    pub source: DeskMateSource,
    /// 输出画面高度上限，等比缩放且不放大。
    pub target_height: u32,
    /// 采集帧率上限。
    pub max_fps: u32,
}

/// 采集到的一帧紧排 RGBA 数据。
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub timestamp_ms: i64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 编码参数；分辨率变化由调用方重建编码器。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncodeSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// 目标码率，单位 bps。
    pub bitrate: u32,
}

/// 当前在线的观看端（平板浏览器）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateViewer {
    pub id: String,
    /// 由 User-Agent 推断的设备名，如「iPad · Safari」。
    pub name: String,
    /// 对端 IP 地址。
    pub address: String,
    /// 连接建立时间戳（毫秒）。
    pub connected_at: i64,
    /// 往返延迟毫秒，尚未测得为 null。
    pub rtt_ms: Option<f32>,
    pub fps: f32,
    pub dropped_frames: u64,
    /// 传输模式：`h264` 或 `jpeg`。
    pub mode: String,
    /// 当前实际画质档位，如 `1080p30 · 8 Mbps`。
    pub quality: String,
}

/// 已配对设备：允许免配对码再次连接。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMatePairedDevice {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub online: bool,
}

/// 编码与传输的实时指标。
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateMetrics {
    pub fps: f32,
    /// 码率，单位 bps。
    pub bitrate: u64,
    /// 单帧编码耗时（毫秒）。
    pub encode_ms: f32,
    pub viewers: usize,
    /// 端到端延迟毫秒，未测得为 null。
    pub latency_ms: Option<f32>,
    pub dropped_frames: u64,
}

/// 局域网服务状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeskMateServerState {
    Stopped,
    Starting,
    Listening,
    Error,
}

/// 系统屏幕录制 / 本地网络权限状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeskMatePermission {
    Unknown,
    Granted,
    Denied,
}

/// 模块整体状态：与 `src/shared/deskmate.ts` 的 `DeskMateState` 严格同构。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskMateState {
    pub server: DeskMateServerState,
    /// 监听端口，未启动为 null。
    pub port: Option<u16>,
    pub addresses: Vec<String>,
    pub primary_address: Option<String>,
    pub pairing_code: Option<String>,
    pub pairing_code_expires_at: Option<i64>,
    pub qr_data_url: Option<String>,
    pub source: Option<DeskMateSource>,
    pub casting: bool,
    pub paused: bool,
    pub quality: String,
    pub viewers: Vec<DeskMateViewer>,
    pub paired_devices: Vec<DeskMatePairedDevice>,
    pub metrics: Option<DeskMateMetrics>,
    pub screen_permission: DeskMatePermission,
    pub error: Option<String>,
    pub max_viewers: usize,
    pub supported: bool,
    pub platform: String,
}

/// 观看端每秒上报的统计（WebSocket 上行 `stats` 消息）。
#[derive(Debug, Clone, Copy, Default)]
pub struct DeskMateViewerStats {
    /// 本秒收到的帧数。
    #[allow(dead_code)]
    pub recv: u64,
    /// 本秒丢弃的帧数。
    pub dropped: u64,
    pub decode_ms: f32,
    pub rtt_ms: f32,
    pub fps: f32,
}
