//! 同桌模块的服务编排层：端口与配对、采集→编码管线、自适应画质、状态快照与事件。
//!
//! 采集与编码跑在独立线程（`start_capture` + 管线线程），命令只做状态切换，
//! 绝不在主线程同步等待抓屏。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::Engine as _;
use parking_lot::Mutex;
use tauri::{AppHandle, Emitter};

use super::adaptive::{quality_label, step_for_quality, AdaptiveController, AUTO_LADDER};
use super::capture::{self, CaptureHandle, UNAVAILABLE_SOURCE};
use super::discovery;
use super::encode::{encode_jpeg, EncodedFrame, VideoEncoder};
use super::model::{
    CaptureConfig, CapturedFrame, DeskMateMetrics, DeskMatePairedDevice, DeskMateServerState,
    DeskMateSource, DeskMateState, DeskMateViewer, EncodeSettings,
};
use super::server::{
    self, EncoderInfo, FramePacket, RunningServer, ServerConfig, ServerCore, PAIRING_TTL_MS,
    PORT_START,
};
use super::store::{normalize_quality, DeskMateStore};
use crate::db::Db;

/// 状态变化事件。
pub const EVENT_STATE: &str = "deskmate:state-changed";
/// 实时指标事件。
pub const EVENT_METRICS: &str = "deskmate:metrics";
/// 无观众自动暂停阈值。
const IDLE_PAUSE_MS: i64 = 5 * 60 * 1000;
/// 关键帧最大间隔。
const KEYFRAME_INTERVAL: Duration = Duration::from_secs(2);
/// JPEG 兼容模式帧间隔（≤ 15fps）。
const JPEG_INTERVAL: Duration = Duration::from_millis(66);
/// JPEG 质量。
const JPEG_QUALITY: u8 = 65;
/// 采集输入分辨率上限（等于自动阶梯最高档，降档时在管线内缩放）。
const CAPTURE_HEIGHT: u32 = 1080;
/// 采集帧率上限。
const CAPTURE_FPS: u32 = 30;
/// 管线读取超时：用于周期性检查停止标志与关键帧请求。
const PIPELINE_POLL: Duration = Duration::from_millis(200);
/// 指标统计窗口。
const METRICS_WINDOW: Duration = Duration::from_millis(500);
/// 连续编码失败达到该次数后降级为 JPEG 帧流。
const MAX_ENCODE_FAILURES: u32 = 5;
/// 权限类错误的识别关键字：命中时保留原文案（已含操作指引）。
const PERMISSION_HINT: &str = "屏幕录制";

/// 管线实时指标：由管线线程写入，服务读取。
#[derive(Debug, Clone, Default)]
pub struct PipelineMetrics {
    pub fps: f32,
    pub bitrate: u64,
    pub encode_ms: f32,
    pub dropped_frames: u64,
}

/// 采集→编码管线句柄。
pub struct PipelineHandle {
    stop: Arc<AtomicBool>,
    ladder: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl PipelineHandle {
    /// 切换画质阶梯；管线线程会在下一帧重建编码器。
    pub fn set_ladder(&self, index: usize) {
        self.ladder.store(index as u32, Ordering::Relaxed);
    }

    /// 管线线程是否已结束（含被回收的情况）。
    fn is_finished(&self) -> bool {
        self.thread
            .as_ref()
            .is_none_or(|thread| thread.is_finished())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            if let Err(error) = thread.join() {
                eprintln!("[deskmate] 编码管线异常退出：{error:?}");
            }
        }
    }
}

impl Drop for PipelineHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 服务内部状态（不含 `core` 中与 HTTP 共享的部分）。
struct Inner {
    server: Option<RunningServer>,
    source: Option<DeskMateSource>,
    casting: bool,
    paused: bool,
    quality: String,
    ticket: Option<(String, i64)>,
    code: Option<(String, i64)>,
    error: Option<String>,
    metrics: DeskMateMetrics,
    last_viewer_seen: i64,
    /// 观众列表与配对设备在线状态的签名，用于判断是否需要广播状态。
    last_viewer_signature: String,
    capture: Option<CaptureHandle>,
    pipeline: Option<PipelineHandle>,
    adaptive: AdaptiveController,
    pipeline_metrics: Arc<Mutex<PipelineMetrics>>,
}

/// 同桌模块的门面：命令与托盘共用同一个实例。
pub struct DeskMateService {
    app: AppHandle,
    store: DeskMateStore,
    inner: Mutex<Inner>,
    core: Arc<ServerCore>,
}

impl DeskMateService {
    pub fn new(app: AppHandle, db: Arc<Db>) -> Self {
        let store = DeskMateStore::new(db);
        let quality = store.load().quality;
        let config = ServerConfig::new(PORT_START, include_str!("viewer/index.html"), &host_name());
        let core = Arc::new(ServerCore::new(config, store.clone()));
        Self {
            app,
            store,
            inner: Mutex::new(Inner {
                server: None,
                source: None,
                casting: false,
                paused: false,
                quality: quality.clone(),
                ticket: None,
                code: None,
                error: None,
                metrics: DeskMateMetrics::default(),
                last_viewer_seen: 0,
                last_viewer_signature: viewer_signature(&core),
                capture: None,
                pipeline: None,
                adaptive: AdaptiveController::new(&quality),
                pipeline_metrics: Arc::new(Mutex::new(PipelineMetrics::default())),
            }),
            core,
        }
    }

    /// 启动 1Hz 调度器：自适应画质、无观众自动暂停与指标事件。
    pub fn start_scheduler(service: Arc<Self>) {
        tauri::async_runtime::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                service.tick();
            }
        });
    }

    /// 绑定端口、启动 mDNS 并准备配对凭据。
    pub fn prepare(&self) -> Result<(), String> {
        let mut inner = self.inner.lock();
        if inner.server.is_none() {
            match server::start(self.core.clone()) {
                Ok(running) => {
                    eprintln!("[deskmate] 局域网服务已启动，端口 {}", running.port);
                    inner.server = Some(running);
                    inner.error = None;
                }
                Err(error) => {
                    inner.error = Some(error.clone());
                    drop(inner);
                    self.emit_state();
                    return Err(error);
                }
            }
        }
        let now = now_ms();
        // 已有有效配对码时不重新签发，避免打断正在输入的配对码。
        if self.core.pairing.lock().code(now).is_none() {
            self.refresh_pairing_locked(&mut inner, now);
        }
        drop(inner);
        self.emit_state();
        Ok(())
    }

    /// 开始投射（必要时先启动服务）。
    pub fn start(&self, source: DeskMateSource, quality: Option<String>) -> Result<(), String> {
        if !discovery::platform_supported() {
            return Err("当前平台暂不支持屏幕采集".to_string());
        }
        let quality = quality
            .map(|value| normalize_quality(&value))
            .unwrap_or_else(|| self.store.load().quality);
        self.store.set_quality(&quality);
        self.prepare()?;

        let mut inner = self.inner.lock();
        stop_pipeline(&mut inner);
        inner.source = Some(source);
        inner.quality = quality.clone();
        inner.adaptive = AdaptiveController::new(&quality);
        inner.casting = false;
        inner.paused = false;
        inner.last_viewer_seen = now_ms();
        if let Err(error) = start_pipeline(&self.core, &mut inner) {
            inner.error = Some(error.clone());
            drop(inner);
            self.emit_state();
            return Err(error);
        }
        inner.casting = true;
        inner.error = None;
        drop(inner);
        self.emit_state();
        Ok(())
    }

    /// 停止投射，保留服务与配对。
    pub fn stop(&self) {
        let mut inner = self.inner.lock();
        stop_pipeline(&mut inner);
        inner.casting = false;
        inner.paused = false;
        inner.metrics = DeskMateMetrics::default();
        drop(inner);
        self.emit_state();
    }

    /// 关闭服务：停管线、断开全部观众、注销 mDNS 并清空配对凭据。
    pub fn close_server(&self) {
        let mut inner = self.inner.lock();
        stop_pipeline(&mut inner);
        inner.casting = false;
        inner.paused = false;
        inner.source = None;
        inner.metrics = DeskMateMetrics::default();
        inner.error = None;
        self.core.registry.disconnect_all();
        if let Some(server) = inner.server.take() {
            server.stop();
        }
        self.core.pairing.lock().clear();
        inner.ticket = None;
        inner.code = None;
        drop(inner);
        self.emit_state();
    }

    /// 切换画质预设并立即请求关键帧。
    pub fn set_quality(&self, quality: &str) {
        let quality = normalize_quality(quality);
        self.store.set_quality(&quality);
        let mut inner = self.inner.lock();
        inner.quality = quality.clone();
        inner.adaptive.reset(&quality);
        let index = inner.adaptive.index();
        if let Some(pipeline) = inner.pipeline.as_ref() {
            pipeline.set_ladder(index);
        }
        self.core
            .registry
            .set_quality(&quality_label(inner.adaptive.step()));
        drop(inner);
        self.core.request_keyframe();
        self.emit_state();
    }

    /// 重新生成 ticket 与 6 位配对码（旧 ticket 立即失效）。
    pub fn refresh_pairing(&self) {
        let mut inner = self.inner.lock();
        let now = now_ms();
        self.refresh_pairing_locked(&mut inner, now);
        drop(inner);
        self.emit_state();
    }

    fn refresh_pairing_locked(&self, inner: &mut Inner, now: i64) {
        let (ticket, code, expires_at) = self.core.pairing.lock().refresh(now, PAIRING_TTL_MS);
        inner.ticket = Some((ticket, expires_at));
        inner.code = Some((code, expires_at));
    }

    /// 把 HTTP 侧的配对状态同步到内部镜像（配对码被使用后会立即失效）。
    fn sync_pairing(&self, inner: &mut Inner, now: i64) {
        let pairing = self.core.pairing.lock();
        inner.code = pairing.code(now);
        inner.ticket = pairing.ticket(now);
    }

    /// 断开指定观看端。
    pub fn disconnect_viewer(&self, id: &str) {
        self.core.registry.disconnect(id);
        self.emit_state();
    }

    /// 移除已配对设备，并断开其在线连接。
    pub fn remove_paired_device(&self, id: &str) {
        let token_hash = self
            .store
            .load()
            .devices
            .into_iter()
            .find(|device| device.id == id)
            .map(|device| device.token_hash);
        self.store.remove_device(id);
        if let Some(token_hash) = token_hash {
            self.core.registry.disconnect_token(&token_hash);
        }
        self.emit_state();
    }

    /// 打开系统权限设置页。
    pub fn open_permission_settings(&self, kind: &str) -> Result<(), String> {
        discovery::open_permission_settings(&self.app, kind)
    }

    /// 退出应用时的同步清理：停管线、断观众、停服务与 mDNS。
    pub fn shutdown(&self) {
        let mut inner = self.inner.lock();
        stop_pipeline(&mut inner);
        inner.casting = false;
        self.core.registry.disconnect_all();
        if let Some(server) = inner.server.take() {
            server.stop();
        }
        self.core.pairing.lock().clear();
        inner.ticket = None;
        inner.code = None;
    }

    /// 按 `DeskMateState` 契约组装快照。
    pub fn snapshot(&self) -> DeskMateState {
        let mut inner = self.inner.lock();
        let now = now_ms();
        self.sync_pairing(&mut inner, now);
        let addresses = discovery::lan_addresses();
        let primary_address = addresses.first().cloned();
        let port = inner.server.as_ref().map(|server| server.port);

        let (pairing_code, pairing_code_expires_at) = match inner.code.as_ref() {
            Some((code, expires_at)) if *expires_at > now => {
                (Some(code.clone()), Some(*expires_at))
            }
            _ => (None, None),
        };
        let qr_data_url = match (inner.ticket.as_ref(), port, primary_address.as_deref()) {
            (Some((ticket, expires_at)), Some(port), Some(primary)) if *expires_at > now => {
                qr_data_url(&format!("http://{primary}:{port}/?t={ticket}"))
            }
            _ => None,
        };

        let viewers = self.core.registry.list();
        let online = self.core.registry.online_token_hashes();
        let paired_devices: Vec<DeskMatePairedDevice> = self
            .store
            .load()
            .devices
            .into_iter()
            .map(|device| DeskMatePairedDevice {
                online: online.contains(&device.token_hash),
                id: device.id,
                name: device.name,
                created_at: device.created_at,
                last_seen_at: device.last_seen_at,
            })
            .collect();

        let metrics = pipeline_metrics(&inner, &viewers);
        let server_state = if inner.server.is_some() {
            DeskMateServerState::Listening
        } else if inner.error.is_some() {
            DeskMateServerState::Error
        } else {
            DeskMateServerState::Stopped
        };

        DeskMateState {
            server: server_state,
            port,
            addresses,
            primary_address,
            pairing_code,
            pairing_code_expires_at,
            qr_data_url,
            source: inner.source.clone(),
            casting: inner.casting,
            paused: inner.paused,
            quality: inner.quality.clone(),
            viewers,
            paired_devices,
            metrics: inner.casting.then_some(metrics),
            screen_permission: discovery::screen_permission(),
            error: inner.error.clone(),
            max_viewers: server::MAX_VIEWERS,
            supported: discovery::platform_supported(),
            platform: crate::state::platform_id(),
        }
    }

    /// 广播最新状态。
    pub fn emit_state(&self) {
        let state = self.snapshot();
        if let Err(error) = self.app.emit(EVENT_STATE, state) {
            eprintln!("[deskmate] 广播状态失败：{error}");
        }
    }

    /// 每秒执行一次：异常检测、观众变化、自适应画质、无观众自动暂停与指标事件。
    fn tick(&self) {
        let stats = self.core.registry.stats_snapshot();
        let viewers = self.core.registry.count();
        let mut changed = false;
        let mut metrics = None;
        {
            let mut inner = self.inner.lock();

            // 观众列表与设备在线状态变化：未投射时也要让面板看到。
            let signature = viewer_signature(&self.core);
            if signature != inner.last_viewer_signature {
                inner.last_viewer_signature = signature;
                changed = true;
            }

            // 采集线程 / 编码管线意外终止：立刻把状态拉回未投射并给出错误提示。
            if inner.casting && self.handle_pipeline_failure(&mut inner) {
                changed = true;
            }

            if inner.casting {
                let now = now_ms();
                if viewers > 0 {
                    inner.last_viewer_seen = now;
                }

                let ceiling = step_for_quality(&inner.quality);
                if let Some(index) = inner.adaptive.evaluate(&stats, ceiling) {
                    if let Some(pipeline) = inner.pipeline.as_ref() {
                        pipeline.set_ladder(index);
                    }
                    self.core
                        .registry
                        .set_quality(&quality_label(inner.adaptive.step()));
                    self.core.request_keyframe();
                    changed = true;
                }

                if viewers == 0 && !inner.paused && now - inner.last_viewer_seen >= IDLE_PAUSE_MS {
                    // 长时间无人观看：暂停采集与编码，服务与配对保持不变。
                    stop_pipeline(&mut inner);
                    inner.paused = true;
                    changed = true;
                } else if viewers > 0 && inner.paused {
                    match start_pipeline(&self.core, &mut inner) {
                        Ok(()) => {
                            inner.paused = false;
                            inner.error = None;
                            changed = true;
                        }
                        Err(error) => {
                            inner.error = Some(error);
                            changed = true;
                        }
                    }
                }

                let current = self.core.registry.list();
                inner.metrics = pipeline_metrics(&inner, &current);
                metrics = Some(inner.metrics.clone());
            }
        }
        if changed {
            self.emit_state();
        }
        if let Some(metrics) = metrics {
            if let Err(error) = self.app.emit(EVENT_METRICS, metrics) {
                eprintln!("[deskmate] 广播指标失败：{error}");
            }
        }
    }

    /// 采集线程或编码管线崩溃时落地错误状态；返回是否发生了状态变化。
    fn handle_pipeline_failure(&self, inner: &mut Inner) -> bool {
        if let Some(message) = inner.capture.as_ref().and_then(CaptureHandle::error) {
            stop_pipeline(inner);
            inner.casting = false;
            inner.paused = false;
            // 权限类文案自带操作指引，原样保留；其余统一为「源已不可用」。
            inner.error = Some(if message.contains(PERMISSION_HINT) {
                message
            } else {
                UNAVAILABLE_SOURCE.to_string()
            });
            return true;
        }
        if inner
            .pipeline
            .as_ref()
            .is_some_and(PipelineHandle::is_finished)
        {
            stop_pipeline(inner);
            inner.casting = false;
            inner.paused = false;
            inner.error = Some("编码管线已停止，请重新开始投射".to_string());
            return true;
        }
        false
    }
}

/// 观众列表（`id|mode`）与在线 token 摘要的签名，用于判断是否需要广播状态。
fn viewer_signature(core: &ServerCore) -> String {
    let mut viewers: Vec<String> = core
        .registry
        .list()
        .into_iter()
        .map(|viewer| format!("{}|{}", viewer.id, viewer.mode))
        .collect();
    viewers.sort();
    let mut online: Vec<String> = core.registry.online_token_hashes().into_iter().collect();
    online.sort();
    format!("{}#{}", viewers.join(","), online.join(","))
}

/// 读取管线指标并补齐观众数与延迟。
fn pipeline_metrics(inner: &Inner, viewers: &[DeskMateViewer]) -> DeskMateMetrics {
    let snapshot = inner.pipeline_metrics.lock().clone();
    DeskMateMetrics {
        fps: snapshot.fps,
        bitrate: snapshot.bitrate,
        encode_ms: snapshot.encode_ms,
        viewers: viewers.len(),
        latency_ms: viewers.iter().find_map(|viewer| viewer.rtt_ms),
        dropped_frames: snapshot.dropped_frames,
    }
}

/// 启动采集与编码管线。
fn start_pipeline(core: &Arc<ServerCore>, inner: &mut Inner) -> Result<(), String> {
    let source = inner
        .source
        .clone()
        .ok_or_else(|| "请先选择要投射的画面源".to_string())?;
    let config = CaptureConfig {
        source,
        target_height: CAPTURE_HEIGHT,
        max_fps: CAPTURE_FPS,
    };
    let (sink, frames) = std::sync::mpsc::sync_channel::<CapturedFrame>(2);
    let capture = capture::start_capture(config, sink)?;

    let ladder = Arc::new(AtomicU32::new(inner.adaptive.index() as u32));
    let stop = Arc::new(AtomicBool::new(false));
    let metrics = inner.pipeline_metrics.clone();
    *metrics.lock() = PipelineMetrics::default();
    *core.encoder_info.lock() = EncoderInfo::default();
    core.registry
        .set_quality(&quality_label(inner.adaptive.step()));

    let thread_stop = stop.clone();
    let thread_ladder = ladder.clone();
    let thread_metrics = metrics.clone();
    let thread_core = core.clone();
    let thread = std::thread::Builder::new()
        .name("deskmate-encode".to_string())
        .spawn(move || {
            run_pipeline(
                frames,
                thread_core,
                thread_stop,
                thread_ladder,
                thread_metrics,
            )
        })
        .map_err(|error| format!("启动编码线程失败：{error}"))?;

    inner.capture = Some(capture);
    inner.pipeline = Some(PipelineHandle {
        stop,
        ladder,
        thread: Some(thread),
    });
    core.request_keyframe();
    Ok(())
}

/// 停止管线与采集线程（先停消费端，再停采集端）。
fn stop_pipeline(inner: &mut Inner) {
    if let Some(mut pipeline) = inner.pipeline.take() {
        pipeline.stop();
    }
    if let Some(mut capture) = inner.capture.take() {
        capture.stop();
        let stats = capture.stats();
        if stats.dropped_frames > 0 {
            eprintln!(
                "[deskmate] 采集期间因队列拥塞丢弃 {} 帧",
                stats.dropped_frames
            );
        }
    }
}

/// 采集停止时（静止画面）用于应答新观众与关键帧请求的帧缓存。
///
/// ScreenCaptureKit 在画面静止时不产生新帧，管线因此不会有输出；
/// 这里缓存最近一次广播的关键帧与 JPEG，超时分支里用当前时间戳重发一份，
/// 让新连上的观众立刻有可解码的入口帧（内部是 `Arc`，克隆成本低）。
#[derive(Default)]
struct CachedFrames {
    /// 最近一次广播的 H.264 关键帧包。
    keyframe: Option<FramePacket>,
    /// 最近一次广播的 JPEG 帧包（可能只含 JPEG）。
    jpeg: Option<FramePacket>,
}

impl CachedFrames {
    /// 记录刚广播的包，供后续重发。
    fn remember(&mut self, packet: &FramePacket) {
        if packet.keyframe && packet.h264.is_some() {
            self.keyframe = Some(packet.clone());
        }
        if packet.jpeg.is_some() {
            self.jpeg = Some(packet.clone());
        }
    }

    /// 编码器重建 / 降级后旧参数集不再可用，关键帧缓存必须作废。
    fn invalidate_keyframe(&mut self) {
        self.keyframe = None;
    }

    /// 组装重发包：时间戳替换为 `now_ms`，关键帧标记保持；无可用缓存时返回 `None`。
    ///
    /// `with_jpeg` 为真且有关键帧缓存时会把最近的 JPEG 附带在同一包里；
    /// 只有 JPEG 缓存时（如 H.264 已降级）单独发一个 JPEG 包。
    fn rebroadcast(&self, now_ms: i64, with_jpeg: bool) -> Option<FramePacket> {
        if let Some(cached) = self.keyframe.as_ref() {
            let mut packet = cached.clone();
            packet.timestamp_ms = now_ms;
            packet.keyframe = true;
            if with_jpeg && packet.jpeg.is_none() {
                packet.jpeg = self.jpeg.as_ref().and_then(|cached| cached.jpeg.clone());
            }
            return Some(packet);
        }
        if !with_jpeg {
            return None;
        }
        let mut packet = self.jpeg.as_ref()?.clone();
        packet.timestamp_ms = now_ms;
        packet.keyframe = false;
        packet.h264 = None;
        Some(packet)
    }
}

/// 编码管线主循环：取帧 → 按阶梯缩放 → H.264 / JPEG 编码 → 广播。
fn run_pipeline(
    receiver: std::sync::mpsc::Receiver<CapturedFrame>,
    core: Arc<ServerCore>,
    stop: Arc<AtomicBool>,
    ladder: Arc<AtomicU32>,
    metrics: Arc<Mutex<PipelineMetrics>>,
) {
    let mut encoder: Option<VideoEncoder> = None;
    let mut encoder_step: Option<usize> = None;
    let mut info = EncoderInfo::default();
    let mut last_keyframe = Instant::now();
    let mut last_jpeg = Instant::now()
        .checked_sub(JPEG_INTERVAL)
        .unwrap_or_else(Instant::now);
    let mut window_start = Instant::now();
    let mut window_frames = 0u32;
    let mut window_bytes = 0u64;
    let mut dropped = 0u64;
    let mut failures = 0u32;
    // H.264 连续失败后本次会话内保持 JPEG 降级，不再重建编码器。
    let mut h264_disabled = false;
    let mut last_encode = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    // 静止画面时用于应答新观众 / 关键帧请求的最近一帧缓存。
    let mut cached = CachedFrames::default();

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // 本 tick 是否已经因为真实新帧广播了关键帧：避免再重发缓存。
        let mut keyframe_sent = false;
        let frame = match receiver.recv_timeout(PIPELINE_POLL) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => {
                flush_metrics(
                    &metrics,
                    &mut window_start,
                    &mut window_frames,
                    &mut window_bytes,
                    dropped,
                );
                // 静止画面可能长时间没有新帧：用缓存立即满足关键帧请求。
                if !keyframe_sent && core.take_keyframe_request() {
                    let with_jpeg = core.registry.any_jpeg() || h264_disabled;
                    match cached.rebroadcast(now_ms(), with_jpeg) {
                        Some(packet) => {
                            // 重发缓存不计入帧率 / 码率，避免指标虚高。
                            let _ = core.frames.send(packet);
                        }
                        None => {
                            // 还没有任何可复用帧：让下一次真实编码带 IDR。
                            if let Some(encoder) = encoder.as_mut() {
                                encoder.force_keyframe();
                            }
                        }
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let index = (ladder.load(Ordering::Relaxed) as usize).min(AUTO_LADDER.len() - 1);
        let step = AUTO_LADDER[index];

        // 降级模式：只出 JPEG，按 15fps 节流，尽量让平板仍能看到画面。
        if h264_disabled {
            if last_jpeg.elapsed() < JPEG_INTERVAL {
                continue;
            }
            last_jpeg = Instant::now();
            let (target_width, target_height) =
                capture::compute_output_size(frame.width, frame.height, step.height);
            let timestamp_ms = frame.timestamp_ms;
            let Some(rgba) = resize_frame(frame, target_width, target_height) else {
                dropped = dropped.saturating_add(1);
                metrics.lock().dropped_frames = dropped;
                continue;
            };
            let started = Instant::now();
            let jpeg = match encode_jpeg(&rgba, target_width, target_height, JPEG_QUALITY) {
                Ok(data) => Some(Arc::new(data)),
                Err(error) => {
                    eprintln!("[deskmate] JPEG 编码失败：{error}");
                    None
                }
            };
            let encode_ms = started.elapsed().as_secs_f32() * 1000.0;
            if let Some(jpeg) = jpeg {
                window_bytes = window_bytes.saturating_add(jpeg.len() as u64);
                window_frames = window_frames.saturating_add(1);
                let packet = FramePacket {
                    timestamp_ms,
                    width: target_width,
                    height: target_height,
                    keyframe: false,
                    h264: None,
                    jpeg: Some(jpeg),
                };
                cached.remember(&packet);
                let _ = core.frames.send(packet);
            }
            {
                let mut snapshot = metrics.lock();
                snapshot.encode_ms = encode_ms;
                snapshot.dropped_frames = dropped;
            }
            flush_metrics(
                &metrics,
                &mut window_start,
                &mut window_frames,
                &mut window_bytes,
                dropped,
            );
            continue;
        }

        // 按阶梯帧率主动节流：降档时真正降低编码帧率，而不只是降低码率。
        if last_encode.elapsed() < Duration::from_secs_f64(1.0 / f64::from(step.fps.max(1))) {
            continue;
        }
        last_encode = Instant::now();
        if encoder_step != Some(index) {
            let (width, height) =
                capture::compute_output_size(frame.width, frame.height, step.height);
            match VideoEncoder::new(EncodeSettings {
                width,
                height,
                fps: step.fps,
                bitrate: step.bitrate,
            }) {
                Ok(mut fresh) => {
                    fresh.force_keyframe();
                    encoder = Some(fresh);
                    encoder_step = Some(index);
                    last_keyframe = Instant::now()
                        .checked_sub(KEYFRAME_INTERVAL)
                        .unwrap_or_else(Instant::now);
                    // 旧参数集无法解码新码流，缓存的关键帧同样作废。
                    cached.invalidate_keyframe();
                    // 新编码器的参数集尚未产出：必须先清空旧 avcC，否则观众会拿旧参数集解码新码流。
                    info = EncoderInfo {
                        width,
                        height,
                        fps: step.fps,
                        avcc: None,
                        codec: None,
                    };
                    core.update_encoder_info(info.clone(), &quality_label(&step));
                }
                Err(error) => {
                    eprintln!("[deskmate] 重建编码器失败：{error}");
                    encoder = None;
                    encoder_step = None;
                    dropped = dropped.saturating_add(1);
                    metrics.lock().dropped_frames = dropped;
                    failures = failures.saturating_add(1);
                    if failures >= MAX_ENCODE_FAILURES {
                        info = EncoderInfo::default();
                        core.update_encoder_info(info.clone(), &quality_label(&step));
                        eprintln!("[deskmate] H.264 编码不可用，已降级为 JPEG");
                        cached.invalidate_keyframe();
                        h264_disabled = true;
                    }
                    continue;
                }
            }
        }

        let Some(active) = encoder.as_mut() else {
            continue;
        };
        let (target_width, target_height) =
            capture::compute_output_size(frame.width, frame.height, step.height);
        let timestamp_ms = frame.timestamp_ms;
        let Some(rgba) = resize_frame(frame, target_width, target_height) else {
            dropped = dropped.saturating_add(1);
            continue;
        };

        if core.take_keyframe_request() || last_keyframe.elapsed() >= KEYFRAME_INTERVAL {
            active.force_keyframe();
        }
        let started = Instant::now();
        let encoded: Option<EncodedFrame> = match active.encode_rgba(&rgba, timestamp_ms) {
            Ok(encoded) => {
                failures = 0;
                encoded
            }
            Err(error) => {
                eprintln!("[deskmate] 编码失败：{error}");
                encoder = None;
                encoder_step = None;
                dropped = dropped.saturating_add(1);
                metrics.lock().dropped_frames = dropped;
                failures = failures.saturating_add(1);
                if failures >= MAX_ENCODE_FAILURES {
                    info = EncoderInfo::default();
                    core.update_encoder_info(info.clone(), &quality_label(&step));
                    eprintln!("[deskmate] H.264 编码不可用，已降级为 JPEG");
                    h264_disabled = true;
                }
                continue;
            }
        };
        let encode_ms = started.elapsed().as_secs_f32() * 1000.0;

        if info.avcc.is_none() {
            if let Some(avcc) = active.avcc() {
                info.avcc = Some(avcc.to_vec());
                info.codec = active.codec_string().map(str::to_string);
                core.update_encoder_info(info.clone(), &quality_label(&step));
            }
        }

        let mut bytes = 0usize;
        let mut keyframe = false;
        let h264 = encoded.map(|frame| {
            bytes += frame.data.len();
            keyframe = frame.keyframe;
            if keyframe {
                last_keyframe = Instant::now();
            }
            Arc::new(frame.data)
        });
        let jpeg = if core.registry.any_jpeg() && last_jpeg.elapsed() >= JPEG_INTERVAL {
            last_jpeg = Instant::now();
            match encode_jpeg(&rgba, target_width, target_height, JPEG_QUALITY) {
                Ok(data) => {
                    bytes += data.len();
                    Some(Arc::new(data))
                }
                Err(error) => {
                    eprintln!("[deskmate] JPEG 编码失败：{error}");
                    None
                }
            }
        } else {
            None
        };

        if h264.is_some() || jpeg.is_some() {
            window_bytes = window_bytes.saturating_add(bytes as u64);
            window_frames = window_frames.saturating_add(1);
            let packet = FramePacket {
                timestamp_ms,
                width: target_width,
                height: target_height,
                keyframe,
                h264,
                jpeg,
            };
            keyframe_sent = packet.keyframe;
            cached.remember(&packet);
            // 无观众时 send 会失败，直接忽略即可。
            let _ = core.frames.send(packet);
        }
        // 编码期间新到的关键帧请求：本 tick 刚发出真实关键帧就不再重发缓存，
        // 留给下一帧带 IDR（静止画面则由超时分支用缓存应答）。
        if !keyframe_sent && core.take_keyframe_request() {
            match cached.rebroadcast(now_ms(), core.registry.any_jpeg() || h264_disabled) {
                Some(packet) => {
                    let _ = core.frames.send(packet);
                }
                None => {
                    if let Some(encoder) = encoder.as_mut() {
                        encoder.force_keyframe();
                    }
                }
            }
        }
        {
            let mut snapshot = metrics.lock();
            snapshot.encode_ms = encode_ms;
            snapshot.dropped_frames = dropped;
        }
        flush_metrics(
            &metrics,
            &mut window_start,
            &mut window_frames,
            &mut window_bytes,
            dropped,
        );
    }
    let mut snapshot = metrics.lock();
    snapshot.fps = 0.0;
    snapshot.bitrate = 0;
}

/// 每 500ms 用窗口内的帧数与字节数估算帧率与码率。
fn flush_metrics(
    metrics: &Arc<Mutex<PipelineMetrics>>,
    window_start: &mut Instant,
    window_frames: &mut u32,
    window_bytes: &mut u64,
    dropped: u64,
) {
    let elapsed = window_start.elapsed();
    if elapsed < METRICS_WINDOW {
        return;
    }
    let seconds = elapsed.as_secs_f32().max(0.001);
    let mut snapshot = metrics.lock();
    snapshot.fps = *window_frames as f32 / seconds;
    snapshot.bitrate = ((*window_bytes as f64 * 8.0) / f64::from(seconds)) as u64;
    snapshot.dropped_frames = dropped;
    *window_start = Instant::now();
    *window_frames = 0;
    *window_bytes = 0;
}

/// 按编码器尺寸缩放帧（尺寸一致时直接复用原始缓冲）。
fn resize_frame(frame: CapturedFrame, width: u32, height: u32) -> Option<Vec<u8>> {
    if width == frame.width && height == frame.height {
        return Some(frame.rgba);
    }
    let image = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)?;
    let resized =
        image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle);
    Some(resized.into_raw())
}

/// 生成二维码 SVG data URL：显式黑白配色，保证深色界面下仍可扫码。
fn qr_data_url(payload: &str) -> Option<String> {
    let code = qrcode::QrCode::new(payload.as_bytes()).ok()?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    Some(format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg)
    ))
}

/// 本机主机名：用于 mDNS 实例名，取不到时回退 `deskmate`。
fn host_name() -> String {
    match sysinfo::System::host_name() {
        Ok(name) if !name.trim().is_empty() => name.trim().to_string(),
        _ => "deskmate".to_string(),
    }
}

/// 当前毫秒时间戳。
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_data_url_is_svg_base64() {
        let url = qr_data_url("http://192.168.1.5:47820/?t=abc").expect("应生成二维码");
        assert!(url.starts_with("data:image/svg+xml;base64,"));
        let encoded = url.trim_start_matches("data:image/svg+xml;base64,");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("应为合法 base64");
        let svg = String::from_utf8(decoded).expect("应为 UTF-8");
        assert!(svg.contains("<svg"));
    }

    #[test]
    fn resize_frame_keeps_size_when_matching() {
        let frame = CapturedFrame {
            timestamp_ms: 1,
            width: 4,
            height: 2,
            rgba: vec![7u8; 4 * 2 * 4],
        };
        let rgba = resize_frame(frame, 4, 2).expect("同尺寸应直接返回");
        assert_eq!(rgba.len(), 4 * 2 * 4);
        let scaled = resize_frame(
            CapturedFrame {
                timestamp_ms: 2,
                width: 4,
                height: 2,
                rgba: vec![7u8; 4 * 2 * 4],
            },
            2,
            2,
        )
        .expect("缩放应成功");
        assert_eq!(scaled.len(), 2 * 2 * 4);
    }

    #[test]
    fn flush_metrics_reports_fps_and_bitrate() {
        let metrics = Arc::new(Mutex::new(PipelineMetrics::default()));
        let mut window_start = Instant::now() - Duration::from_millis(600);
        let mut frames = 30u32;
        let mut bytes = 500_000u64;
        flush_metrics(&metrics, &mut window_start, &mut frames, &mut bytes, 3);
        let snapshot = metrics.lock().clone();
        assert!(snapshot.fps > 0.0, "应估算出帧率");
        assert!(snapshot.bitrate > 0, "应估算出码率");
        assert_eq!(snapshot.dropped_frames, 3);
        assert_eq!(frames, 0, "窗口应复位");
    }

    /// 构造测试用帧包：`h264` / `jpeg` 直接给出负载。
    fn test_packet(
        timestamp_ms: i64,
        keyframe: bool,
        h264: Option<&[u8]>,
        jpeg: Option<&[u8]>,
    ) -> FramePacket {
        FramePacket {
            timestamp_ms,
            width: 64,
            height: 64,
            keyframe,
            h264: h264.map(|data| Arc::new(data.to_vec())),
            jpeg: jpeg.map(|data| Arc::new(data.to_vec())),
        }
    }

    #[test]
    fn cached_frames_return_none_without_cache() {
        let cached = CachedFrames::default();
        assert!(cached.rebroadcast(1_000, false).is_none(), "无缓存不应重发");
        assert!(
            cached.rebroadcast(1_000, true).is_none(),
            "无缓存时即使需要 JPEG 也不应重发"
        );
    }

    #[test]
    fn cached_frames_rebroadcast_refreshes_timestamp_and_keeps_keyframe() {
        let mut cached = CachedFrames::default();
        cached.remember(&test_packet(100, true, Some(&[1, 2, 3]), None));
        let resent = cached.rebroadcast(9_000, false).expect("应能重发关键帧");
        assert_eq!(resent.timestamp_ms, 9_000, "应使用当前时间戳");
        assert!(resent.keyframe, "重发包必须仍标记为关键帧");
        assert_eq!(
            resent.h264.as_deref().map(|data| data.as_slice()),
            Some(&[1u8, 2, 3][..])
        );
        assert!(resent.jpeg.is_none(), "没有 JPEG 需求时不应附带");
    }

    #[test]
    fn cached_frames_rebroadcast_attaches_jpeg_when_requested() {
        let mut cached = CachedFrames::default();
        cached.remember(&test_packet(100, true, Some(&[1, 2, 3]), None));
        cached.remember(&test_packet(120, false, Some(&[4, 5]), Some(&[9, 9])));
        let with_jpeg = cached.rebroadcast(9_000, true).expect("应能重发");
        assert!(with_jpeg.keyframe);
        assert_eq!(
            with_jpeg.jpeg.as_deref().map(|data| data.as_slice()),
            Some(&[9u8, 9][..])
        );
        let without_jpeg = cached.rebroadcast(9_000, false).expect("应能重发");
        assert!(without_jpeg.jpeg.is_none());
    }

    #[test]
    fn cached_frames_rebroadcast_jpeg_only_packet() {
        let mut cached = CachedFrames::default();
        // H.264 降级场景：只有 JPEG 缓存。
        cached.remember(&test_packet(120, false, None, Some(&[9, 9])));
        let resent = cached
            .rebroadcast(9_000, true)
            .expect("兼容模式应能重发 JPEG");
        assert_eq!(resent.timestamp_ms, 9_000);
        assert!(!resent.keyframe);
        assert!(resent.h264.is_none());
        assert!(resent.jpeg.is_some());
        // 观众不需要 JPEG 时不做重发，交回 `force_keyframe` 兜底。
        assert!(cached.rebroadcast(9_000, false).is_none());
    }

    #[test]
    fn cached_frames_ignore_delta_packets_for_keyframe_cache() {
        let mut cached = CachedFrames::default();
        cached.remember(&test_packet(100, false, Some(&[4, 5]), None));
        assert!(
            cached.rebroadcast(9_000, false).is_none(),
            "非关键帧不应被当作入口帧缓存"
        );
        // 携带 JPEG 的非关键帧包仍应更新 JPEG 缓存。
        cached.remember(&test_packet(120, false, Some(&[6, 7]), Some(&[8])));
        assert!(cached.keyframe.is_none());
        let resent = cached.rebroadcast(9_000, true).expect("JPEG 缓存应可用");
        assert!(resent.jpeg.is_some());
        assert!(resent.h264.is_none());
    }

    #[test]
    fn cached_frames_invalidate_keyframe_keeps_jpeg() {
        let mut cached = CachedFrames::default();
        cached.remember(&test_packet(100, true, Some(&[1]), Some(&[2])));
        cached.invalidate_keyframe();
        let resent = cached.rebroadcast(9_000, true).expect("JPEG 缓存仍可用");
        assert!(!resent.keyframe, "旧参数集的关键帧不能再用");
        assert!(resent.h264.is_none());
    }

    /// 编码管线冒烟测试：真实 openh264 编码并广播 H.264 / JPEG 帧。
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn pipeline_encodes_and_broadcasts_frames() {
        let db = Arc::new(crate::db::Db::open_in_memory().expect("内存数据库应可用"));
        let core = Arc::new(ServerCore::new(
            ServerConfig::new(PORT_START, "<html></html>", "测试主机"),
            DeskMateStore::new(db),
        ));
        // 一台 JPEG 兼容模式观众，验证 JPEG 分支。
        let session = core
            .registry
            .add("iPad".to_string(), "192.168.1.20".to_string(), None)
            .expect("注册应成功");
        core.registry.set_mode(&session.id, "jpeg");

        let (sender, receiver) = std::sync::mpsc::sync_channel::<CapturedFrame>(2);
        let stop = Arc::new(AtomicBool::new(false));
        let ladder = Arc::new(AtomicU32::new(0));
        let metrics = Arc::new(Mutex::new(PipelineMetrics::default()));
        let mut frames = core.frames.subscribe();
        let worker = {
            let core = core.clone();
            let stop = stop.clone();
            let ladder = ladder.clone();
            let metrics = metrics.clone();
            std::thread::spawn(move || run_pipeline(receiver, core, stop, ladder, metrics))
        };

        for index in 0..3 {
            let mut rgba = vec![0u8; 64 * 64 * 4];
            for (offset, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let value = (offset + index * 17) as u8;
                pixel[0] = value;
                pixel[1] = 255 - value;
                pixel[2] = value / 2;
                pixel[3] = 255;
            }
            sender
                .send(CapturedFrame {
                    timestamp_ms: index as i64 * 33,
                    width: 64,
                    height: 64,
                    rgba,
                })
                .expect("投递帧应成功");
        }

        let mut h264_seen = false;
        let mut jpeg_seen = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !(h264_seen && jpeg_seen) {
            match frames.try_recv() {
                Ok(packet) => {
                    h264_seen |= packet.h264.is_some();
                    jpeg_seen |= packet.jpeg.is_some();
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        stop.store(true, Ordering::Relaxed);
        drop(sender);
        worker.join().expect("管线线程应正常退出");

        assert!(h264_seen, "应广播 H.264 帧");
        assert!(jpeg_seen, "有 JPEG 观众时应广播 JPEG 帧");
        let info = core.encoder_info.lock().clone();
        assert!(info.avcc.is_some(), "编码后应得到 avcC");
        assert!(info.codec.is_some());
        assert_eq!((info.width, info.height), (64, 64));
        assert_eq!(core.registry.list()[0].quality, "1080p30 · 8 Mbps");
        assert!(metrics.lock().encode_ms >= 0.0);
    }

    /// 等待满足条件的广播帧，超时返回 `None`。
    fn wait_packet(
        frames: &mut tokio::sync::broadcast::Receiver<FramePacket>,
        timeout: Duration,
        predicate: impl Fn(&FramePacket) -> bool,
    ) -> Option<FramePacket> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            match frames.try_recv() {
                Ok(packet) if predicate(&packet) => return Some(packet),
                Ok(_) => continue,
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        None
    }

    /// 静止画面（不再有新采集帧）时，关键帧请求应由缓存帧立即满足。
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn pipeline_rebroadcasts_cached_keyframe_when_idle() {
        let db = Arc::new(crate::db::Db::open_in_memory().expect("内存数据库应可用"));
        let core = Arc::new(ServerCore::new(
            ServerConfig::new(PORT_START, "<html></html>", "测试主机"),
            DeskMateStore::new(db),
        ));
        let (sender, receiver) = std::sync::mpsc::sync_channel::<CapturedFrame>(2);
        let stop = Arc::new(AtomicBool::new(false));
        let ladder = Arc::new(AtomicU32::new(0));
        let metrics = Arc::new(Mutex::new(PipelineMetrics::default()));
        let mut frames = core.frames.subscribe();
        let worker = {
            let core = core.clone();
            let stop = stop.clone();
            let ladder = ladder.clone();
            let metrics = metrics.clone();
            std::thread::spawn(move || run_pipeline(receiver, core, stop, ladder, metrics))
        };

        // 只投递一帧真实画面，让管线广播出关键帧并建立缓存。
        let mut rgba = vec![0u8; 64 * 64 * 4];
        for (offset, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let value = offset as u8;
            pixel[0] = value;
            pixel[1] = 255 - value;
            pixel[2] = value / 2;
            pixel[3] = 255;
        }
        sender
            .send(CapturedFrame {
                timestamp_ms: 1,
                width: 64,
                height: 64,
                rgba,
            })
            .expect("投递帧应成功");

        let first = wait_packet(&mut frames, Duration::from_secs(5), |packet| {
            packet.keyframe && packet.h264.is_some()
        })
        .expect("真实帧应广播关键帧");

        // 之后不再投递任何帧（模拟静止画面），请求关键帧应由缓存重发。
        core.request_keyframe();
        let resent = wait_packet(&mut frames, Duration::from_secs(5), |packet| {
            packet.keyframe && packet.h264.is_some()
        })
        .expect("静止画面下应重发缓存关键帧");

        stop.store(true, Ordering::Relaxed);
        drop(sender);
        worker.join().expect("管线线程应正常退出");

        assert_eq!(resent.h264, first.h264, "重发内容应与缓存的关键帧一致");
        assert!(
            resent.timestamp_ms > first.timestamp_ms,
            "重发应使用当前时间戳：{} vs {}",
            resent.timestamp_ms,
            first.timestamp_ms
        );
        // 重发不计入码率 / 帧率窗口，指标不应被抬高。
        assert!(metrics.lock().bitrate < 1_000_000);
    }
}
