//! 局域网 HTTP / WebSocket 服务。
//!
//! 不依赖 `AppHandle`，仅通过 `ServerCore` 共享注册表、配对状态、帧广播与配置，
//! 因此可以直接用 `tower::ServiceExt::oneshot` 做集成测试。
//!
//! 路由：
//! - `GET /`：内嵌观看端页面（严格 CSP、`no-store`）；
//! - `GET /api/info`：服务信息；
//! - `POST /api/pair`：配对口令或二维码 ticket 换 token；
//! - `GET /ws?token=...`：H.264 / JPEG 帧流与统计上行。

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, FromRequestParts, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tokio::sync::Notify;

use super::discovery::{self, MdnsAdvertiser};
use super::model::{DeskMateViewer, DeskMateViewerStats};
use super::store::{hash_token, DeskMateStore, PairedDeviceRecord};

/// 端口分配区间起始值（含）。
pub const PORT_START: u16 = 47820;
/// 端口分配区间结束值（含）。
pub const PORT_END: u16 = 47829;
/// 同时在线观看端上限。
pub const MAX_VIEWERS: usize = 4;
/// 配对码 / ticket 有效期。
pub const PAIRING_TTL_MS: i64 = 5 * 60 * 1000;
/// 同一 IP 允许的连续配对失败次数。
const MAX_PAIR_FAILURES: u32 = 5;
/// 触发冷却后的等待时长。
const PAIR_COOLDOWN_MS: i64 = 60 * 1000;
/// 帧广播通道容量：满则丢弃最旧帧，保证画面「最新」。
const FRAME_CHANNEL_CAPACITY: usize = 4;
/// 心跳间隔。
const HEARTBEAT: Duration = Duration::from_secs(5);
/// 观看端页面 CSP。
const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
     img-src 'self' data: blob:; connect-src 'self' ws:; font-src 'self'";

/// 一帧待广播的数据：H.264（AVCC）与 JPEG 共用同一个包。
#[derive(Debug, Clone)]
pub struct FramePacket {
    pub timestamp_ms: i64,
    /// 帧宽高：预留给观看端 OSD 与 JPEG 占位尺寸展示。
    #[allow(dead_code)]
    pub width: u32,
    #[allow(dead_code)]
    pub height: u32,
    pub keyframe: bool,
    pub h264: Option<Arc<Vec<u8>>>,
    pub jpeg: Option<Arc<Vec<u8>>>,
}

/// 当前编码器信息：用于 WebSocket `hello` 消息。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncoderInfo {
    pub avcc: Option<Vec<u8>>,
    pub codec: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// 服务配置。
pub struct ServerConfig {
    /// 优先尝试的端口，被占用时依次向后尝试。
    pub port: u16,
    /// 观看端页面（`include_str!` 静态资源）。
    pub html: &'static str,
    /// mDNS 广播名称。
    pub name: String,
}

impl ServerConfig {
    pub fn new(port: u16, html: &'static str, name: &str) -> Self {
        Self {
            port,
            html,
            name: name.to_string(),
        }
    }
}

/// 观看端注册表内部条目。
struct ViewerHandle {
    viewer: DeskMateViewer,
    token_hash: Option<String>,
    disconnect: Arc<Notify>,
    stats: DeskMateViewerStats,
}

/// 注册一个观看端后返回的会话信息。
#[derive(Debug)]
pub struct ViewerSession {
    pub id: String,
    pub disconnect: Arc<Notify>,
}

#[derive(Default)]
struct RegistryInner {
    viewers: Vec<ViewerHandle>,
    quality: String,
}

/// 线程安全的观看端注册表（上限 4）。
#[derive(Default)]
pub struct ViewerRegistry {
    inner: Mutex<RegistryInner>,
}

impl ViewerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册观看端；超过上限返回中文错误。
    pub fn add(
        &self,
        name: String,
        address: String,
        token_hash: Option<String>,
    ) -> Result<ViewerSession, String> {
        let mut inner = self.inner.lock();
        if inner.viewers.len() >= MAX_VIEWERS {
            return Err(format!("同时观看设备已达上限（{MAX_VIEWERS} 台）"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let disconnect = Arc::new(Notify::new());
        let quality = inner.quality.clone();
        inner.viewers.push(ViewerHandle {
            viewer: DeskMateViewer {
                id: id.clone(),
                name,
                address,
                connected_at: now_ms(),
                rtt_ms: None,
                fps: 0.0,
                dropped_frames: 0,
                mode: "h264".to_string(),
                quality,
            },
            token_hash,
            disconnect: disconnect.clone(),
            stats: DeskMateViewerStats::default(),
        });
        Ok(ViewerSession { id, disconnect })
    }

    pub fn remove(&self, id: &str) {
        self.inner
            .lock()
            .viewers
            .retain(|handle| handle.viewer.id != id);
    }

    pub fn list(&self) -> Vec<DeskMateViewer> {
        self.inner
            .lock()
            .viewers
            .iter()
            .map(|handle| handle.viewer.clone())
            .collect()
    }

    /// 与 `list` 同义：对外只暴露公开字段。
    #[allow(dead_code)]
    pub fn snapshot_public(&self) -> Vec<DeskMateViewer> {
        self.list()
    }

    pub fn set_stats(&self, id: &str, stats: &DeskMateViewerStats) {
        let mut inner = self.inner.lock();
        if let Some(handle) = inner
            .viewers
            .iter_mut()
            .find(|handle| handle.viewer.id == id)
        {
            handle.stats = *stats;
            handle.viewer.fps = stats.fps;
            handle.viewer.dropped_frames =
                handle.viewer.dropped_frames.saturating_add(stats.dropped);
            handle.viewer.rtt_ms = if stats.rtt_ms > 0.0 {
                Some(stats.rtt_ms)
            } else {
                handle.viewer.rtt_ms
            };
        }
    }

    /// 累计丢帧数（广播滞后或被跳过）。
    pub fn record_dropped(&self, id: &str, dropped: u64) {
        let mut inner = self.inner.lock();
        if let Some(handle) = inner
            .viewers
            .iter_mut()
            .find(|handle| handle.viewer.id == id)
        {
            handle.viewer.dropped_frames = handle.viewer.dropped_frames.saturating_add(dropped);
        }
    }

    pub fn set_mode(&self, id: &str, mode: &str) {
        let mut inner = self.inner.lock();
        if let Some(handle) = inner
            .viewers
            .iter_mut()
            .find(|handle| handle.viewer.id == id)
        {
            handle.viewer.mode = mode.to_string();
        }
    }

    /// 通知该观看端的连接任务退出（不去锁内等待）。
    pub fn request_disconnect(&self, id: &str) {
        let notify = self
            .inner
            .lock()
            .viewers
            .iter()
            .find(|handle| handle.viewer.id == id)
            .map(|handle| handle.disconnect.clone());
        if let Some(notify) = notify {
            notify.notify_waiters();
        }
    }

    /// 立即移除并通知断开。
    pub fn disconnect(&self, id: &str) {
        self.request_disconnect(id);
        self.remove(id);
    }

    /// 断开使用指定 token 摘要的全部连接（撤销设备时调用）。
    pub fn disconnect_token(&self, token_hash: &str) {
        let ids: Vec<String> = self
            .inner
            .lock()
            .viewers
            .iter()
            .filter(|handle| handle.token_hash.as_deref() == Some(token_hash))
            .map(|handle| handle.viewer.id.clone())
            .collect();
        for id in ids {
            self.disconnect(&id);
        }
    }

    pub fn disconnect_all(&self) {
        let notifies: Vec<Arc<Notify>> = {
            let mut inner = self.inner.lock();
            let notifies = inner
                .viewers
                .iter()
                .map(|handle| handle.disconnect.clone())
                .collect();
            inner.viewers.clear();
            notifies
        };
        for notify in notifies {
            notify.notify_waiters();
        }
    }

    pub fn count(&self) -> usize {
        self.inner.lock().viewers.len()
    }

    /// 是否有观看端使用 JPEG 兼容模式。
    pub fn any_jpeg(&self) -> bool {
        self.inner
            .lock()
            .viewers
            .iter()
            .any(|handle| handle.viewer.mode == "jpeg")
    }

    /// 供自适应控制器使用的统计快照。
    pub fn stats_snapshot(&self) -> Vec<DeskMateViewerStats> {
        self.inner
            .lock()
            .viewers
            .iter()
            .map(|handle| handle.stats)
            .collect()
    }

    /// 当前在线观看端对应的 token 摘要，用于标记已配对设备在线状态。
    pub fn online_token_hashes(&self) -> HashSet<String> {
        self.inner
            .lock()
            .viewers
            .iter()
            .filter_map(|handle| handle.token_hash.clone())
            .collect()
    }

    /// 更新所有观看端展示的画质文案。
    pub fn set_quality(&self, label: &str) {
        let mut inner = self.inner.lock();
        inner.quality = label.to_string();
        for handle in inner.viewers.iter_mut() {
            handle.viewer.quality = label.to_string();
        }
    }
}

/// 配对请求的错误：`throttled` 为真时返回 429。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairError {
    pub message: String,
    pub throttled: bool,
}

impl PairError {
    fn unauthorized(message: &str) -> Self {
        Self {
            message: message.to_string(),
            throttled: false,
        }
    }

    fn throttled(message: String) -> Self {
        Self {
            message,
            throttled: true,
        }
    }
}

#[derive(Default)]
struct FailureRecord {
    count: u32,
    cooldown_until: i64,
}

/// ticket / 6 位配对码 / 失败冷却状态。
#[derive(Default)]
pub struct PairingState {
    ticket: Option<(String, i64)>,
    code: Option<(String, i64)>,
    failures: HashMap<IpAddr, FailureRecord>,
}

impl PairingState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 清空 ticket 与配对码（关闭服务时调用）。
    pub fn clear(&mut self) {
        self.ticket = None;
        self.code = None;
        self.failures.clear();
    }

    /// 生成新的 ticket 与 6 位配对码，返回过期时间戳。
    pub fn refresh(&mut self, now: i64, ttl_ms: i64) -> (String, String, i64) {
        let ticket = random_token(24);
        let code = random_code();
        let expires_at = now + ttl_ms;
        self.ticket = Some((ticket.clone(), expires_at));
        self.code = Some((code.clone(), expires_at));
        (ticket, code, expires_at)
    }

    /// 注入配对码（测试与手动刷新用）。
    #[allow(dead_code)]
    pub fn set_code(&mut self, code: String, expires_at: i64) {
        self.code = Some((code, expires_at));
    }

    /// 注入 ticket（测试与手动刷新用）。
    #[allow(dead_code)]
    pub fn set_ticket(&mut self, ticket: String, expires_at: i64) {
        self.ticket = Some((ticket, expires_at));
    }

    /// 当前有效的配对码与过期时间；过期后返回 None。
    #[allow(dead_code)]
    pub fn code(&self, now: i64) -> Option<(String, i64)> {
        self.code
            .as_ref()
            .filter(|(_, expires_at)| *expires_at > now)
            .map(|(code, expires_at)| (code.clone(), *expires_at))
    }

    /// 当前有效的 ticket 与过期时间。
    #[allow(dead_code)]
    pub fn ticket(&self, now: i64) -> Option<(String, i64)> {
        self.ticket
            .as_ref()
            .filter(|(_, expires_at)| *expires_at > now)
            .map(|(ticket, expires_at)| (ticket.clone(), *expires_at))
    }

    /// 剩余冷却毫秒数。
    pub fn cooldown_remaining(&self, ip: IpAddr, now: i64) -> Option<i64> {
        self.failures
            .get(&ip)
            .map(|record| record.cooldown_until - now)
            .filter(|remaining| *remaining > 0)
    }

    /// 校验配对码或 ticket；成功后配对码立即失效。
    pub fn verify(
        &mut self,
        ip: IpAddr,
        code: Option<&str>,
        ticket: Option<&str>,
        now: i64,
    ) -> Result<(), PairError> {
        if let Some(remaining) = self.cooldown_remaining(ip, now) {
            let seconds = (remaining as f64 / 1000.0).ceil() as i64;
            return Err(PairError::throttled(format!(
                "配对失败次数过多，请 {seconds} 秒后重试"
            )));
        }
        if let Some(code) = code.map(str::trim).filter(|code| !code.is_empty()) {
            let matched = self
                .code
                .as_ref()
                .is_some_and(|(current, expires_at)| *expires_at > now && current == code);
            if matched {
                self.code = None;
                self.failures.remove(&ip);
                return Ok(());
            }
            let expired = self
                .code
                .as_ref()
                .is_none_or(|(_, expires_at)| *expires_at <= now);
            let message = if expired {
                "配对码已失效，请在电脑端刷新"
            } else {
                "配对码错误，请检查后重试"
            };
            return Err(self.fail(ip, now, message));
        }
        if let Some(ticket) = ticket.map(str::trim).filter(|ticket| !ticket.is_empty()) {
            let matched = self
                .ticket
                .as_ref()
                .is_some_and(|(current, expires_at)| *expires_at > now && current == ticket);
            if matched {
                self.failures.remove(&ip);
                return Ok(());
            }
            return Err(self.fail(ip, now, "配对链接已失效，请重新扫码或改用配对码"));
        }
        Err(PairError::unauthorized("请提供配对码或配对链接"))
    }

    /// 记录一次失败；达到上限时进入冷却并返回 429 文案。
    fn fail(&mut self, ip: IpAddr, now: i64, message: &str) -> PairError {
        let record = self.failures.entry(ip).or_default();
        record.count += 1;
        if record.count >= MAX_PAIR_FAILURES {
            record.count = 0;
            record.cooldown_until = now + PAIR_COOLDOWN_MS;
            return PairError::throttled(format!(
                "配对失败次数过多，请 {} 秒后重试",
                PAIR_COOLDOWN_MS / 1000
            ));
        }
        PairError::unauthorized(message)
    }
}

/// 服务共享状态：不持有 `AppHandle`，可独立测试。
pub struct ServerCore {
    pub config: ServerConfig,
    pub registry: Arc<ViewerRegistry>,
    pub pairing: Arc<Mutex<PairingState>>,
    pub store: DeskMateStore,
    pub frames: broadcast::Sender<FramePacket>,
    pub encoder_info: Arc<Mutex<EncoderInfo>>,
    /// 采集管线需要投递关键帧时由 WS 侧置位。
    pub keyframe_request: Arc<AtomicBool>,
}

impl ServerCore {
    pub fn new(config: ServerConfig, store: DeskMateStore) -> Self {
        let (frames, _receiver) = broadcast::channel(FRAME_CHANNEL_CAPACITY);
        Self {
            config,
            registry: Arc::new(ViewerRegistry::new()),
            pairing: Arc::new(Mutex::new(PairingState::new())),
            store,
            frames,
            encoder_info: Arc::new(Mutex::new(EncoderInfo::default())),
            keyframe_request: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 更新编码器信息并同步观看端展示的画质文案。
    pub fn update_encoder_info(&self, info: EncoderInfo, label: &str) {
        *self.encoder_info.lock() = info;
        self.registry.set_quality(label);
    }

    /// 请求下一帧为关键帧。
    pub fn request_keyframe(&self) {
        self.keyframe_request.store(true, Ordering::Relaxed);
    }

    /// 取出并清除关键帧请求标志。
    pub fn take_keyframe_request(&self) -> bool {
        self.keyframe_request.swap(false, Ordering::Relaxed)
    }
}

/// 运行中的服务句柄。
pub struct RunningServer {
    pub port: u16,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    task: tauri::async_runtime::JoinHandle<()>,
    mdns: Option<MdnsAdvertiser>,
}

impl RunningServer {
    /// 停止服务：注销 mDNS、关闭监听并释放端口。
    pub fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(mut mdns) = self.mdns.take() {
            mdns.stop();
        }
        self.task.abort();
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(mut mdns) = self.mdns.take() {
            mdns.stop();
        }
        self.task.abort();
    }
}

/// 在 47820–47829 中绑定首个可用端口并启动服务。
pub fn start(core: Arc<ServerCore>) -> Result<RunningServer, String> {
    let mut bound: Option<(u16, std::net::TcpListener)> = None;
    for port in core.config.port.max(PORT_START)..=PORT_END {
        match std::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)) {
            Ok(listener) => {
                bound = Some((port, listener));
                break;
            }
            Err(_) => continue,
        }
    }
    let Some((port, listener)) = bound else {
        return Err("端口被占用，请关闭占用程序后重试".to_string());
    };
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("初始化服务失败：{error}"))?;

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let app = router(core.clone());
    let task = tauri::async_runtime::spawn(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("[deskmate] 绑定监听失败：{error}");
                return;
            }
        };
        let serve = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = shutdown_rx.await;
        });
        if let Err(error) = serve.await {
            eprintln!("[deskmate] 局域网服务异常退出：{error}");
        }
    });
    let mdns = MdnsAdvertiser::start(port, &core.config.name);
    Ok(RunningServer {
        port,
        shutdown: Some(shutdown_tx),
        task,
        mdns,
    })
}

/// 构建路由；对外公开以便集成测试直接 `oneshot`。
pub fn router(core: Arc<ServerCore>) -> Router {
    Router::new()
        .route("/", get(index_handler))
        .route("/api/info", get(info_handler))
        .route("/api/pair", post(pair_handler))
        .route("/ws", get(ws_handler))
        .route_layer(middleware::from_fn(require_private_network))
        .with_state(core)
}

/// 仅允许私有网段与回环地址访问；否则 403。
async fn require_private_network(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if !is_private_ip(addr.ip()) {
        return error_response(StatusCode::FORBIDDEN, "仅允许同一局域网内的设备访问");
    }
    next.run(request).await
}

fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

async fn index_handler(State(core): State<Arc<ServerCore>>) -> Response {
    let mut response = Response::new(Body::from(core.config.html));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn info_handler() -> Response {
    Json(json!({
        "name": env!("CARGO_PKG_NAME"),
        "version": env!("CARGO_PKG_VERSION"),
        "pairRequired": true,
        "maxViewers": MAX_VIEWERS,
    }))
    .into_response()
}

#[derive(serde::Deserialize, Default)]
struct PairRequest {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    ticket: Option<String>,
}

async fn pair_handler(
    State(core): State<Arc<ServerCore>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let request: PairRequest = if body.is_empty() {
        PairRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(request) => request,
            Err(_) => return error_response(StatusCode::BAD_REQUEST, "请求格式不正确"),
        }
    };
    let now = now_ms();
    if let Err(error) = core.pairing.lock().verify(
        addr.ip(),
        request.code.as_deref(),
        request.ticket.as_deref(),
        now,
    ) {
        let status = if error.throttled {
            StatusCode::TOO_MANY_REQUESTS
        } else {
            StatusCode::UNAUTHORIZED
        };
        return error_response(status, &error.message);
    }

    let token = random_token(32);
    let token_hash = hash_token(&token);
    let device_id = uuid::Uuid::new_v4().to_string();
    let device_name = discovery::viewer_name_from_ua(&user_agent(&headers));
    let record = PairedDeviceRecord {
        id: device_id.clone(),
        name: device_name.clone(),
        token_hash,
        created_at: now,
        last_seen_at: Some(now),
    };
    if let Err(message) = core.store.add_device(record) {
        return error_response(StatusCode::CONFLICT, &message);
    }
    Json(json!({
        "token": token,
        "deviceId": device_id,
        "deviceName": device_name,
    }))
    .into_response()
}

#[derive(serde::Deserialize, Default)]
struct WsQuery {
    #[serde(default)]
    token: Option<String>,
}

async fn ws_handler(
    State(core): State<Arc<ServerCore>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(query): Query<WsQuery>,
    headers: HeaderMap,
    request: Request<Body>,
) -> Response {
    let Some(token) = query
        .token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
    else {
        return error_response(StatusCode::UNAUTHORIZED, "缺少访问凭据，请重新扫码配对");
    };
    let token_hash = hash_token(token);
    let Some(device) = core.store.find_by_token_hash(&token_hash) else {
        return error_response(StatusCode::UNAUTHORIZED, "访问凭据已失效，请重新配对");
    };
    let name = discovery::viewer_name_from_ua(&user_agent(&headers));
    let name = if name == "未知设备" && !device.name.trim().is_empty() {
        device.name.clone()
    } else {
        name
    };

    // 先校验 token，再尝试升级，保证无凭据时稳定返回 401 而不是 400。
    let (mut parts, _body) = request.into_parts();
    let Ok(ws) = WebSocketUpgrade::from_request_parts(&mut parts, &()).await else {
        return error_response(StatusCode::BAD_REQUEST, "当前连接不支持 WebSocket");
    };
    let address = addr.ip().to_string();
    ws.on_upgrade(move |socket| handle_socket(core, socket, device.id, name, address, token_hash))
}

/// 单个观看端的连接任务。
async fn handle_socket(
    core: Arc<ServerCore>,
    socket: WebSocket,
    device_id: String,
    name: String,
    address: String,
    token_hash: String,
) {
    let (mut sender, mut receiver) = socket.split();
    let session = match core.registry.add(name, address, Some(token_hash)) {
        Ok(session) => session,
        Err(message) => {
            let payload = json!({ "type": "error", "message": message }).to_string();
            let _ = sender.send(Message::Text(payload.into())).await;
            let _ = sender.send(Message::Close(None)).await;
            return;
        }
    };

    let mut frames = core.frames.subscribe();
    let mut mode = "h264".to_string();
    let mut needs_keyframe = true;
    let mut sent_info = send_hello(&mut sender, &core).await;
    if sent_info.is_none() {
        core.request_keyframe();
    }
    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            received = frames.recv() => {
                match received {
                    Ok(packet) => {
                        if !send_packet(&mut sender, &core, &session.id, &packet, &mode, &mut needs_keyframe, &mut sent_info).await {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        // 积压导致丢帧：请求关键帧，等待下一个 IDR 再恢复。
                        needs_keyframe = true;
                        core.request_keyframe();
                        core.registry.record_dropped(&session.id, skipped);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        handle_client_text(&core, &session.id, text.as_str(), &mut mode, &mut needs_keyframe);
                    }
                    Some(Ok(Message::Binary(_))) | Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                }
            }
            _ = session.disconnect.notified() => break,
            _ = heartbeat.tick() => {
                if sent_info.is_none() {
                    sent_info = send_hello(&mut sender, &core).await;
                }
                let ping = json!({ "type": "ping", "t": now_ms() }).to_string();
                if sender.send(Message::Text(ping.into())).await.is_err() {
                    break;
                }
            }
        }
    }

    core.registry.remove(&session.id);
    core.store.touch_device(&device_id, now_ms());
}

/// 发送 `hello`（含 avcC）或 `waiting`；返回已发出的编码器信息。
async fn send_hello(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    core: &Arc<ServerCore>,
) -> Option<EncoderInfo> {
    let info = core.encoder_info.lock().clone();
    match info.avcc.as_deref().filter(|avcc| !avcc.is_empty()) {
        Some(avcc) => {
            let payload = hello_payload(&info, avcc);
            if sender.send(Message::Text(payload.into())).await.is_err() {
                return None;
            }
            Some(info)
        }
        None => {
            let payload = json!({ "type": "waiting" }).to_string();
            let _ = sender.send(Message::Text(payload.into())).await;
            None
        }
    }
}

/// 组装 `hello` 消息（含 base64 的 avcC）。
fn hello_payload(info: &EncoderInfo, avcc: &[u8]) -> String {
    json!({
        "type": "hello",
        "codec": "h264",
        "codecString": info.codec,
        "description": base64::engine::general_purpose::STANDARD.encode(avcc),
        "width": info.width,
        "height": info.height,
        "fps": info.fps,
    })
    .to_string()
}

/// 按观看端模式发送一帧；返回 `false` 表示连接已断开。
async fn send_packet(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    core: &Arc<ServerCore>,
    viewer_id: &str,
    packet: &FramePacket,
    mode: &str,
    needs_keyframe: &mut bool,
    sent_info: &mut Option<EncoderInfo>,
) -> bool {
    let wants_jpeg = mode == "jpeg";
    // 分辨率 / 参数集变化时重新下发 hello，避免解码器沿用旧 avcC。
    if !wants_jpeg {
        let info = core.encoder_info.lock().clone();
        if let Some(avcc) = info.avcc.as_deref().filter(|avcc| !avcc.is_empty()) {
            if sent_info.as_ref() != Some(&info) {
                let payload = hello_payload(&info, avcc);
                if sender.send(Message::Text(payload.into())).await.is_err() {
                    return false;
                }
                *sent_info = Some(info);
                *needs_keyframe = true;
            }
        }
    }
    let payload = if wants_jpeg {
        packet.jpeg.as_ref()
    } else {
        packet.h264.as_ref()
    };
    // 该模式暂无对应数据（例如还没生成 JPEG）：跳过但不丢连接。
    let Some(data) = payload else {
        return true;
    };
    if !wants_jpeg && *needs_keyframe && !packet.keyframe {
        core.request_keyframe();
        core.registry.record_dropped(viewer_id, 1);
        return true;
    }
    if !wants_jpeg && packet.keyframe {
        *needs_keyframe = false;
    }

    let frame_type: u8 = if wants_jpeg {
        3
    } else if packet.keyframe {
        1
    } else {
        2
    };
    let mut buffer = Vec::with_capacity(13 + data.len());
    buffer.push(frame_type);
    buffer.extend_from_slice(&(packet.timestamp_ms.max(0) as u64).to_be_bytes());
    buffer.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buffer.extend_from_slice(data);
    sender.send(Message::Binary(buffer.into())).await.is_ok()
}

/// 处理上行控制消息。
fn handle_client_text(
    core: &Arc<ServerCore>,
    viewer_id: &str,
    text: &str,
    mode: &mut String,
    needs_keyframe: &mut bool,
) {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return;
    };
    match value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "stats" => {
            let stats = DeskMateViewerStats {
                recv: value.get("recv").and_then(Value::as_u64).unwrap_or(0),
                dropped: value.get("dropped").and_then(Value::as_u64).unwrap_or(0),
                decode_ms: value.get("decodeMs").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                rtt_ms: value.get("rttMs").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                fps: value.get("fps").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            };
            core.registry.set_stats(viewer_id, &stats);
        }
        "request-keyframe" => {
            *needs_keyframe = true;
            core.request_keyframe();
        }
        "set-codec" => {
            let codec = value
                .get("codec")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if codec == "jpeg" || codec == "h264" {
                *mode = codec.to_string();
                core.registry.set_mode(viewer_id, codec);
                if codec == "h264" {
                    *needs_keyframe = true;
                    core.request_keyframe();
                }
            }
        }
        _ => {}
    }
}

fn user_agent(headers: &HeaderMap) -> String {
    headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn error_response(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// 生成 URL 安全的随机 token。
fn random_token(bytes: usize) -> String {
    use rand::RngCore;

    let mut buffer = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buffer);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer)
}

/// 生成 6 位数字配对码。
fn random_code() -> String {
    use rand::Rng;

    let value: u32 = rand::rng().random_range(0..1_000_000);
    format!("{value:06}")
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const UA: &str = "Mozilla/5.0 (iPad; CPU OS 16_6 like Mac OS X) AppleWebKit/605.1.15 \
        (KHTML, like Gecko) Version/16.6 Mobile/15E148 Safari/604.1";

    fn core() -> Arc<ServerCore> {
        let db = Arc::new(Db::open_in_memory().expect("内存数据库应可用"));
        Arc::new(ServerCore::new(
            ServerConfig::new(PORT_START, "<html></html>", "测试主机"),
            DeskMateStore::new(db),
        ))
    }

    fn request(method: &str, uri: &str) -> axum::http::request::Builder {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::USER_AGENT, UA);
        builder = builder.extension(ConnectInfo(SocketAddr::from(([192, 168, 1, 20], 51_000))));
        builder
    }

    async fn body_json(response: Response) -> Value {
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("读取响应体")
            .to_bytes();
        serde_json::from_slice(&bytes).expect("响应应为 JSON")
    }

    #[tokio::test]
    async fn info_returns_expected_fields() {
        let app = router(core());
        let response = app
            .oneshot(
                request("GET", "/api/info")
                    .body(Body::empty())
                    .expect("请求"),
            )
            .await
            .expect("响应");
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await;
        assert_eq!(body["name"], env!("CARGO_PKG_NAME"));
        assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(body["pairRequired"], true);
        assert_eq!(body["maxViewers"], MAX_VIEWERS);
    }

    #[tokio::test]
    async fn index_page_has_no_store_and_csp() {
        let app = router(core());
        let response = app
            .oneshot(request("GET", "/").body(Body::empty()).expect("请求"))
            .await
            .expect("响应");
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(
            headers.get(header::CACHE_CONTROL).expect("no-store"),
            "no-store"
        );
        assert!(headers
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("default-src 'none'")));
    }

    #[tokio::test]
    async fn ws_requires_token() {
        let app = router(core());
        let response = app
            .oneshot(request("GET", "/ws").body(Body::empty()).expect("请求"))
            .await
            .expect("响应");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = body_json(response).await;
        assert!(body["error"].as_str().is_some_and(|text| !text.is_empty()));
    }

    #[tokio::test]
    async fn ws_rejects_unknown_token() {
        let app = router(core());
        let response = app
            .oneshot(
                request("GET", "/ws?token=not-a-real-token")
                    .body(Body::empty())
                    .expect("请求"),
            )
            .await
            .expect("响应");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn pair_rejects_wrong_code() {
        let core = core();
        core.pairing
            .lock()
            .set_code("123456".to_string(), now_ms() + PAIRING_TTL_MS);
        let app = router(core);
        let response = app
            .oneshot(
                request("POST", "/api/pair")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"code":"000000"}"#))
                    .expect("请求"),
            )
            .await
            .expect("响应");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = body_json(response).await;
        assert_eq!(body["error"], "配对码错误，请检查后重试");
    }

    #[tokio::test]
    async fn pair_with_valid_code_issues_token() {
        let core = core();
        core.pairing
            .lock()
            .set_code("123456".to_string(), now_ms() + PAIRING_TTL_MS);
        let app = router(core.clone());
        let response = app
            .oneshot(
                request("POST", "/api/pair")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"code":"123456"}"#))
                    .expect("请求"),
            )
            .await
            .expect("响应");
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await;
        let token = body["token"].as_str().expect("应返回 token");
        assert!(!token.is_empty());
        assert_eq!(body["deviceName"], "iPad · Safari");
        // token 仅存摘要：按摘要可查到设备，明文不入库。
        let device = core
            .store
            .find_by_token_hash(&hash_token(token))
            .expect("应能按摘要找到设备");
        assert_eq!(body["deviceId"], device.id);
        // 配对码一次性：再次使用应失效。
        assert!(core.pairing.lock().code(now_ms()).is_none());
    }

    #[tokio::test]
    async fn pair_throttles_after_five_failures() {
        let core = core();
        core.pairing
            .lock()
            .set_code("123456".to_string(), now_ms() + PAIRING_TTL_MS);
        let app = router(core);
        for _ in 0..MAX_PAIR_FAILURES {
            let response = app
                .clone()
                .oneshot(
                    request("POST", "/api/pair")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(r#"{"code":"111111"}"#))
                        .expect("请求"),
                )
                .await
                .expect("响应");
            assert!(matches!(
                response.status(),
                StatusCode::UNAUTHORIZED | StatusCode::TOO_MANY_REQUESTS
            ));
        }
        let response = app
            .oneshot(
                request("POST", "/api/pair")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"code":"123456"}"#))
                    .expect("请求"),
            )
            .await
            .expect("响应");
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn non_private_network_is_forbidden() {
        let app = router(core());
        let request = Request::builder()
            .method("GET")
            .uri("/api/info")
            .extension(ConnectInfo(SocketAddr::from(([8, 8, 8, 8], 51_000))))
            .body(Body::empty())
            .expect("请求");
        let response = app.oneshot(request).await.expect("响应");
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn loopback_is_allowed() {
        let app = router(core());
        let request = Request::builder()
            .method("GET")
            .uri("/api/info")
            .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 51_000))))
            .body(Body::empty())
            .expect("请求");
        let response = app.oneshot(request).await.expect("响应");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[test]
    fn registry_rejects_fifth_viewer() {
        let registry = ViewerRegistry::new();
        for index in 0..MAX_VIEWERS {
            registry
                .add(
                    format!("设备 {index}"),
                    "192.168.1.10".to_string(),
                    Some(format!("hash-{index}")),
                )
                .expect("未达上限应成功");
        }
        let error = registry
            .add("第五台".to_string(), "192.168.1.11".to_string(), None)
            .expect_err("第 5 台应被拒绝");
        assert_eq!(error, "同时观看设备已达上限（4 台）");
        assert_eq!(registry.count(), MAX_VIEWERS);
        assert_eq!(registry.online_token_hashes().len(), MAX_VIEWERS);
    }

    #[test]
    fn registry_tracks_stats_and_mode() {
        let registry = ViewerRegistry::new();
        registry.set_quality("1080p30 · 8 Mbps");
        let session = registry
            .add("iPad".to_string(), "192.168.1.10".to_string(), None)
            .expect("注册应成功");
        assert!(registry.list()[0].quality.starts_with("1080p30"));
        assert!(!registry.any_jpeg());

        registry.set_mode(&session.id, "jpeg");
        assert!(registry.any_jpeg());
        assert_eq!(registry.list()[0].mode, "jpeg");

        registry.set_stats(
            &session.id,
            &DeskMateViewerStats {
                recv: 30,
                dropped: 2,
                decode_ms: 12.0,
                rtt_ms: 18.0,
                fps: 29.0,
            },
        );
        let viewer = &registry.list()[0];
        assert_eq!(viewer.fps, 29.0);
        assert_eq!(viewer.rtt_ms, Some(18.0));
        assert_eq!(viewer.dropped_frames, 2);
        assert_eq!(registry.stats_snapshot()[0].decode_ms, 12.0);

        registry.disconnect(&session.id);
        assert_eq!(registry.count(), 0);
        assert!(!registry.any_jpeg());
    }

    #[test]
    fn pairing_state_handles_expiry_and_cooldown() {
        let mut pairing = PairingState::new();
        let now = 1_000_000;
        let (ticket, code, expires_at) = pairing.refresh(now, PAIRING_TTL_MS);
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|ch| ch.is_ascii_digit()));
        assert_eq!(expires_at, now + PAIRING_TTL_MS);
        assert_eq!(pairing.code(now).expect("有效").0, code);
        assert!(pairing.code(expires_at).is_none());
        assert!(pairing.ticket(expires_at).is_none());

        let ip: IpAddr = "192.168.1.30".parse().expect("IPv4");
        assert!(pairing.verify(ip, Some("000000"), None, now).is_err());
        assert!(pairing.verify(ip, None, Some(ticket.as_str()), now).is_ok());
        // ticket 可重复使用（同一二维码可多设备），配对码一次即失效。
        assert!(pairing.verify(ip, None, Some(ticket.as_str()), now).is_ok());
        assert!(pairing.verify(ip, Some(code.as_str()), None, now).is_ok());
        assert!(pairing.verify(ip, Some(code.as_str()), None, now).is_err());

        // 连续失败达到上限后进入冷却。
        let mut pairing = PairingState::new();
        pairing.set_code("999999".to_string(), now + PAIRING_TTL_MS);
        let mut throttled = false;
        for _ in 0..MAX_PAIR_FAILURES {
            if pairing
                .verify(ip, Some("111111"), None, now)
                .expect_err("应失败")
                .throttled
            {
                throttled = true;
            }
        }
        assert!(throttled, "第 5 次失败应触发冷却");
        let error = pairing
            .verify(ip, Some("999999"), None, now)
            .expect_err("冷却期内应拒绝");
        assert!(error.throttled);
        // 冷却结束后恢复。
        assert!(pairing
            .verify(ip, Some("999999"), None, now + PAIR_COOLDOWN_MS + 1)
            .is_ok());
    }

    #[tokio::test]
    async fn running_server_serves_http_and_releases_port() {
        use std::io::{Read, Write};

        let core = core();
        let running = start(core).expect("服务应能启动");
        let port = running.port;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).expect("应能连接");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("设置超时");
        stream
            .write_all(b"GET /api/info HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .expect("发送请求");
        let mut buffer = Vec::new();
        stream.read_to_end(&mut buffer).expect("读取响应");
        let text = String::from_utf8_lossy(&buffer);
        assert!(text.starts_with("HTTP/1.1 200"), "实际响应：{text}");
        assert!(text.contains("maxViewers"));
        running.stop();
        // 端口应被释放。
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
    }

    #[tokio::test]
    async fn websocket_upgrade_streams_handshake_messages() {
        use std::io::{Read, Write};

        let core = core();
        let token = "test-token";
        core.store
            .add_device(PairedDeviceRecord {
                id: "device-1".to_string(),
                name: "iPad".to_string(),
                token_hash: hash_token(token),
                created_at: 1,
                last_seen_at: None,
            })
            .expect("写入设备应成功");
        let running = start(core).expect("服务应能启动");
        let mut stream =
            std::net::TcpStream::connect(("127.0.0.1", running.port)).expect("应能连接");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .expect("设置超时");
        let request = format!(
            "GET /ws?token={token} HTTP/1.1\r\n\
             Host: 127.0.0.1\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             User-Agent: {UA}\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).expect("发送握手");

        let mut received = Vec::new();
        let mut chunk = [0u8; 1024];
        for _ in 0..8 {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    received.extend_from_slice(&chunk[..read]);
                    if String::from_utf8_lossy(&received).contains("waiting") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let text = String::from_utf8_lossy(&received).to_string();
        assert!(text.starts_with("HTTP/1.1 101"), "实际响应：{text}");
        assert!(text.to_lowercase().contains("sec-websocket-accept"));
        // 编码器尚未产出帧时应先下发 waiting 并请求关键帧。
        assert!(text.contains("waiting"), "实际响应：{text}");
        drop(stream);
        running.stop();
    }

    #[test]
    fn frame_packet_carries_h264_and_jpeg() {
        let jpeg = Arc::new(vec![0xFF, 0xD8, 0xFF, 0xD9]);
        let packet = FramePacket {
            timestamp_ms: 1234,
            width: 1280,
            height: 720,
            keyframe: true,
            h264: Some(Arc::new(vec![1, 2, 3])),
            jpeg: Some(jpeg.clone()),
        };
        assert_eq!(packet.h264.as_ref().map(|data| data.len()), Some(3));
        assert_eq!(packet.jpeg.as_ref().map(|data| data.len()), Some(4));
        assert!(packet.keyframe);
    }
}
