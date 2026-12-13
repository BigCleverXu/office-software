//! 屏幕采集：来源枚举、单帧预览与采集线程。
//!
//! macOS / Windows 使用 `xcap` 抓屏；其他平台仅提供「不支持」桩，
//! 保证 Linux CI 可以正常 `cargo clippy` / `cargo test`。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// 采集线程致命错误槽：线程写入，服务读取。
type ErrorSlot = Arc<Mutex<Option<String>>>;

/// 来源 id 失效时的统一文案。
pub const UNAVAILABLE_SOURCE: &str = "所选画面源已不可用，请重新选择";
/// 采集线程 panic 时的统一文案。
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
const PANIC_ERROR: &str = "采集线程异常退出，请重新选择画面源";
/// 非 macOS / Windows 平台的统一文案。
#[cfg_attr(any(target_os = "macos", target_os = "windows"), allow(dead_code))]
const UNSUPPORTED_PLATFORM: &str = "当前平台暂不支持屏幕采集";
/// `stop()` 等待采集线程退出的上限。
const JOIN_TIMEOUT: Duration = Duration::from_secs(2);
/// 静止画面保活间隔：即使画面不动也要定期送帧，维持观看端解码与画质评估。
const KEEPALIVE_INTERVAL: Duration = Duration::from_millis(1000);

/// 采集线程的实时指标。
// 指标字段供诊断与后续 OSD 使用，当前只有丢帧数参与运行期判断。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureStats {
    /// 实际帧率（按已发送帧数 / 运行时长估算）。
    pub fps: f32,
    /// 最近一帧「抓取 + 缩放」耗时（毫秒）。
    pub capture_ms: f32,
    /// 通道满而丢弃的帧数。
    pub dropped_frames: u64,
    /// 因画面静止而跳过的帧数。
    pub static_frames: u64,
    /// 已成功送入通道的帧数。
    pub frames: u64,
}

/// 采集线程共享的计数器。
#[derive(Default)]
struct StatsCounters {
    dropped: AtomicU64,
    static_skipped: AtomicU64,
    frames: AtomicU64,
    capture_micros: AtomicU64,
}

/// 采集线程句柄：停止、存活判断与指标读取。
pub struct CaptureHandle {
    stop: Arc<AtomicBool>,
    stats: Arc<StatsCounters>,
    error: ErrorSlot,
    started: Instant,
    thread: Option<JoinHandle<()>>,
}

impl CaptureHandle {
    fn new(
        stop: Arc<AtomicBool>,
        stats: Arc<StatsCounters>,
        error: ErrorSlot,
        thread: JoinHandle<()>,
    ) -> Self {
        Self {
            stop,
            stats,
            error,
            started: Instant::now(),
            thread: Some(thread),
        }
    }

    /// 采集线程的致命错误（源失效、抓屏失败、线程 panic），正常运行时为 `None`。
    pub fn error(&self) -> Option<String> {
        self.error.lock().clone()
    }

    /// 置停止标志并等待线程退出，最多等待 2 秒，超时后放弃等待以免界面卡死。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let Some(thread) = self.thread.take() else {
            return;
        };
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = thread.join();
            let _ = done_tx.send(());
        });
        if done_rx.recv_timeout(JOIN_TIMEOUT).is_err() {
            eprintln!(
                "[deskmate] 采集线程未在 {} 秒内退出，已放弃等待",
                JOIN_TIMEOUT.as_secs()
            );
        }
    }

    /// 线程是否仍在运行。
    #[allow(dead_code)]
    pub fn is_running(&self) -> bool {
        if self.stop.load(Ordering::Relaxed) {
            return false;
        }
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    /// 读取当前指标快照。
    pub fn stats(&self) -> CaptureStats {
        let frames = self.stats.frames.load(Ordering::Relaxed);
        let elapsed = self.started.elapsed().as_secs_f32();
        CaptureStats {
            fps: if elapsed > 0.0 {
                frames as f32 / elapsed
            } else {
                0.0
            },
            capture_ms: self.stats.capture_micros.load(Ordering::Relaxed) as f32 / 1000.0,
            dropped_frames: self.stats.dropped.load(Ordering::Relaxed),
            static_frames: self.stats.static_skipped.load(Ordering::Relaxed),
            frames,
        }
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        // 句柄被丢弃时至少要通知线程退出，避免采集线程泄漏。
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 按目标高度等比缩放，不放大、宽高取偶数、最小为 2。
pub fn compute_output_size(src_w: u32, src_h: u32, target_height: u32) -> (u32, u32) {
    let src_w = src_w.max(1);
    let src_h = src_h.max(1);
    let (mut width, mut height) = (src_w, src_h);
    if target_height >= 2 && src_h > target_height {
        let scale = f64::from(target_height) / f64::from(src_h);
        height = target_height;
        width = ((f64::from(src_w) * scale).round() as u32).clamp(1, src_w);
    }
    (even_at_least_two(width), even_at_least_two(height))
}

/// 向下取偶并保证最小 2：H.264 要求宽高为偶数。
fn even_at_least_two(value: u32) -> u32 {
    (value & !1).max(2)
}

/// 网格采样列数。
const GRID_COLUMNS: u32 = 40;
/// 网格采样行数。
const GRID_ROWS: u32 = 24;
/// 单通道差异阈值：超过即视为该采样单元变化。
const PIXEL_DIFF_THRESHOLD: u8 = 8;
/// 变化单元比例低于该值视为静止。
const CHANGE_RATIO_THRESHOLD: f32 = 0.005;

/// 静态画面检测：40×24 网格采样，避免逐像素比较 4K 帧。
#[derive(Default)]
pub struct StaticDetector {
    previous: Option<Vec<u8>>,
}

impl StaticDetector {
    pub fn new() -> Self {
        Self::default()
    }

    /// 与上一次采样比较：返回 `true` 表示画面有变化（或首帧 / 尺寸变化）需要发送。
    pub fn observe(&mut self, rgba: &[u8], width: u32, height: u32) -> bool {
        if width == 0 || height == 0 || rgba.len() < width as usize * height as usize * 4 {
            return true;
        }
        let sample = sample_grid(rgba, width, height);
        let changed = match self.previous.as_deref() {
            None => true,
            Some(previous) if previous.len() != sample.len() => true,
            Some(previous) => {
                let mut changed_cells = 0usize;
                for (old, new) in previous
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .zip(sample.as_chunks::<3>().0.iter())
                {
                    if old
                        .iter()
                        .zip(new.iter())
                        .any(|(a, b)| a.abs_diff(*b) > PIXEL_DIFF_THRESHOLD)
                    {
                        changed_cells += 1;
                    }
                }
                let total = (GRID_COLUMNS * GRID_ROWS) as f32;
                changed_cells as f32 / total >= CHANGE_RATIO_THRESHOLD
            }
        };
        self.previous = Some(sample);
        changed
    }
}

/// 按 40×24 网格取 RGB 采样点，输出长度固定为 `GRID_COLUMNS * GRID_ROWS * 3`。
fn sample_grid(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = width as usize * 4;
    let max_x = width as usize - 1;
    let max_y = height as usize - 1;
    let mut sample = Vec::with_capacity((GRID_COLUMNS * GRID_ROWS * 3) as usize);
    for row in 0..GRID_ROWS {
        let y = ((u64::from(row) * u64::from(height)) / u64::from(GRID_ROWS)) as usize;
        let y = y.min(max_y);
        for column in 0..GRID_COLUMNS {
            let x = ((u64::from(column) * u64::from(width)) / u64::from(GRID_COLUMNS)) as usize;
            let x = x.min(max_x);
            let index = y * stride + x * 4;
            sample.extend_from_slice(&rgba[index..index + 3]);
        }
    }
    sample
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod platform {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{RecvTimeoutError, SyncSender, TrySendError};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use base64::Engine as _;
    use image::imageops::FilterType;
    use image::RgbaImage;
    use parking_lot::Mutex;
    use xcap::{CaptureRegion, Monitor, OutputSize, VideoRecorderOptions, Window};

    use super::super::encode::encode_jpeg;
    use super::super::model::{
        CaptureConfig, CapturedFrame, DeskMateMonitor, DeskMateRegion, DeskMateSource,
        DeskMateSourceKind, DeskMateSources, DeskMateWindow,
    };
    use super::{
        compute_output_size, CaptureHandle, ErrorSlot, StaticDetector, StatsCounters,
        KEEPALIVE_INTERVAL, PANIC_ERROR, UNAVAILABLE_SOURCE,
    };

    /// 预览图 JPEG 质量。
    const PREVIEW_QUALITY: u8 = 70;
    /// 帧率上限，避免误配导致空转。
    const MAX_FPS: u32 = 120;
    /// 采集区域非法时的统一文案。
    const INVALID_REGION: &str = "采集区域无效，请重新选择";
    /// 流式录制的内部队列容量：只保留最新帧，旧帧被新帧替换。
    const STREAM_CHANNEL_CAPACITY: usize = 2;
    /// 流式采集的取帧超时：超时说明画面静止，继续等待而不是判错。
    const STREAM_RECV_TIMEOUT: Duration = Duration::from_millis(200);

    /// 采集目标：显示器或窗口；两者都只在采集线程内部构造，无需跨线程传递。
    enum CaptureTarget {
        Monitor(Monitor),
        Window(Window),
    }

    impl CaptureTarget {
        fn capture(
            &self,
            kind: DeskMateSourceKind,
            region: Option<&DeskMateRegion>,
        ) -> Result<RgbaImage, String> {
            match self {
                Self::Monitor(monitor) => {
                    if kind == DeskMateSourceKind::Region {
                        let region = region.ok_or_else(|| INVALID_REGION.to_string())?;
                        return capture_region(monitor, region);
                    }
                    let image = monitor
                        .capture_image()
                        .map_err(|error| capture_error("抓取显示器画面失败", &error))?;
                    crop_region(image, region)
                }
                Self::Window(window) => {
                    let image = window
                        .capture_image()
                        .map_err(|error| capture_error("抓取窗口画面失败", &error))?;
                    crop_region(image, region)
                }
            }
        }
    }

    /// 枚举显示器与窗口。
    pub fn list_sources() -> Result<DeskMateSources, String> {
        let monitors = Monitor::all().map_err(|error| capture_error("枚举显示器失败", &error))?;
        let mut monitors: Vec<DeskMateMonitor> =
            monitors.iter().filter_map(monitor_entry).collect();
        // 主屏优先，其余按名称稳定排序。
        monitors.sort_by(|left, right| {
            right
                .is_primary
                .cmp(&left.is_primary)
                .then_with(|| left.name.cmp(&right.name))
        });

        let windows = Window::all().map_err(|error| capture_error("枚举窗口失败", &error))?;
        let windows: Vec<DeskMateWindow> = windows.iter().filter_map(window_entry).collect();

        Ok(DeskMateSources { monitors, windows })
    }

    /// 抓取一帧并返回 JPEG data URL。
    pub fn preview_source(source: &DeskMateSource, max_width: u32) -> Result<String, String> {
        let target = resolve(source)?;
        let image = target.capture(source.kind, source.region.as_ref())?;
        let (width, height) = image.dimensions();
        let limit = max_width.max(1);
        let image = if width > limit {
            let scale = f64::from(limit) / f64::from(width);
            let scaled_height = ((f64::from(height) * scale).round() as u32).max(2);
            image::imageops::resize(&image, limit, scaled_height, FilterType::Triangle)
        } else {
            image
        };
        let (width, height) = image.dimensions();
        let jpeg = encode_jpeg(&image.into_raw(), width, height, PREVIEW_QUALITY)?;
        Ok(format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        ))
    }

    /// 启动采集线程；`sink` 容量建议为 2，满则丢帧且绝不阻塞。
    pub fn start_capture(
        config: CaptureConfig,
        sink: SyncSender<CapturedFrame>,
    ) -> Result<CaptureHandle, String> {
        // 目标只在采集线程内解析一次（平台句柄不可跨线程传递），
        // 这里只做与平台无关的参数校验，非法时同步返回中文错误。
        parse_id(&config.source.id)?;
        if config.source.kind == DeskMateSourceKind::Region {
            match config.source.region.as_ref() {
                Some(region)
                    if region.x >= 0 && region.y >= 0 && region.width > 0 && region.height > 0 => {}
                _ => return Err(INVALID_REGION.to_string()),
            }
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(StatsCounters::default());
        let error: ErrorSlot = Arc::new(Mutex::new(None));
        let stop_flag = stop.clone();
        let counters = stats.clone();
        let slot = error.clone();
        let thread = thread::Builder::new()
            .name("deskmate-capture".to_string())
            .spawn(move || {
                let loop_slot = slot.clone();
                // panic 也要落到错误槽，否则服务层会一直以为还在投射。
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    capture_loop(config, sink, stop_flag, counters, loop_slot)
                }));
                if outcome.is_err() {
                    *slot.lock() = Some(PANIC_ERROR.to_string());
                }
            })
            .map_err(|error| format!("启动采集线程失败：{error}"))?;
        Ok(CaptureHandle::new(stop, stats, error, thread))
    }

    /// 采集线程主体：解析一次目标后，显示器 / 区域走流式录制，窗口仍逐帧截图。
    fn capture_loop(
        config: CaptureConfig,
        sink: SyncSender<CapturedFrame>,
        stop: Arc<AtomicBool>,
        stats: Arc<StatsCounters>,
        error: ErrorSlot,
    ) {
        let target = match resolve(&config.source) {
            Ok(target) => target,
            Err(message) => {
                eprintln!("[deskmate] {message}");
                fail(&error, &stop, message);
                return;
            }
        };
        let outcome = match &target {
            CaptureTarget::Monitor(monitor) => {
                capture_monitor_loop(&config, monitor, &sink, &stop, &stats)
            }
            CaptureTarget::Window(window) => {
                capture_window_loop(&config, window, &sink, &stop, &stats)
            }
        };
        if let Err(message) = outcome {
            eprintln!("[deskmate] {message}");
            fail(&error, &stop, message);
        }
    }

    /// 显示器 / 区域的流式采集：ScreenCaptureKit / DXGI 连续出帧，不再逐帧截图。
    fn capture_monitor_loop(
        config: &CaptureConfig,
        monitor: &Monitor,
        sink: &SyncSender<CapturedFrame>,
        stop: &AtomicBool,
        stats: &StatsCounters,
    ) -> Result<(), String> {
        let mut options = VideoRecorderOptions::default()
            .fps(config.max_fps.clamp(1, MAX_FPS))
            // 光标属于画面内容，第二屏讲解时需要看到。
            .captures_cursor(true)
            .excludes_own_windows(true)
            // Retina 屏直接输出逻辑分辨率，省掉一半后的像素搬运。
            .output_size(OutputSize::Logical)
            .channel_capacity(STREAM_CHANNEL_CAPACITY);
        if let Some(region) = config.source.region.as_ref() {
            options = options.region(region_in_monitor_units(monitor, region)?);
        }
        let (recorder, receiver) = monitor
            .video_recorder_with_options(options)
            .map_err(|error| capture_error("创建屏幕录制流失败", &error))?;
        recorder
            .start()
            .map_err(|error| capture_error("启动屏幕录制流失败", &error))?;

        let mut pipeline = FramePipeline::new(config.target_height, sink, stats);
        let outcome = loop {
            if stop.load(Ordering::Relaxed) {
                break Ok(());
            }
            match receiver.recv_timeout(STREAM_RECV_TIMEOUT) {
                Ok(frame) => {
                    let started = Instant::now();
                    // 尺寸与缓冲区不一致时丢弃该帧，避免后续缩放越界。
                    let Some(image) = RgbaImage::from_raw(frame.width, frame.height, frame.raw)
                    else {
                        continue;
                    };
                    if !pipeline.push(started, image) {
                        break Ok(());
                    }
                }
                // 画面静止时上游不出帧，超时继续等待。
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    break Err(capture_error(
                        "屏幕采集已中断",
                        &"系统停止提供画面，请重新选择画面源",
                    ));
                }
            }
        };
        if let Err(error) = recorder.stop() {
            eprintln!("[deskmate] 停止屏幕录制流失败：{error}");
        }
        outcome
    }

    /// 窗口的逐帧截图循环：窗口流式录制 API 尚不可用，保留轮询并限速。
    fn capture_window_loop(
        config: &CaptureConfig,
        window: &Window,
        sink: &SyncSender<CapturedFrame>,
        stop: &AtomicBool,
        stats: &StatsCounters,
    ) -> Result<(), String> {
        let fps = config.max_fps.clamp(1, MAX_FPS);
        let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
        let mut pipeline = FramePipeline::new(config.target_height, sink, stats);
        let mut next = Instant::now();
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let started = Instant::now();
            let image = window
                .capture_image()
                .map_err(|error| capture_error("抓取窗口画面失败", &error))?;
            let image = crop_region(image, config.source.region.as_ref())?;
            if !pipeline.push(started, image) {
                return Ok(());
            }

            // 以固定节拍推进，落后时不累积补帧。
            next += interval;
            let now = Instant::now();
            if next > now {
                thread::sleep(next - now);
            } else {
                next = now;
            }
        }
    }

    /// 单帧处理流水线：尺寸适配 → 静态检测 → 非阻塞投递。
    struct FramePipeline<'a> {
        target_height: u32,
        sink: &'a SyncSender<CapturedFrame>,
        stats: &'a StatsCounters,
        detector: StaticDetector,
        size: Option<(u32, u32)>,
        last_sent: Option<Instant>,
    }

    impl<'a> FramePipeline<'a> {
        fn new(
            target_height: u32,
            sink: &'a SyncSender<CapturedFrame>,
            stats: &'a StatsCounters,
        ) -> Self {
            Self {
                target_height,
                sink,
                stats,
                detector: StaticDetector::new(),
                size: None,
                last_sent: None,
            }
        }

        /// 处理一帧，`started` 为取到帧的时刻；返回 `false` 表示接收端已关闭。
        fn push(&mut self, started: Instant, image: RgbaImage) -> bool {
            let (source_width, source_height) = image.dimensions();
            let (width, height) =
                compute_output_size(source_width, source_height, self.target_height);
            let image = if (width, height) == (source_width, source_height) {
                image
            } else {
                image::imageops::resize(&image, width, height, FilterType::Triangle)
            };
            let (width, height) = image.dimensions();
            let rgba = image.into_raw();

            // 分辨率变化会让 40×24 采样网格错位，必须重置检测器。
            if self.size != Some((width, height)) {
                self.detector = StaticDetector::new();
                self.size = Some((width, height));
            }
            let changed = self.detector.observe(&rgba, width, height);
            let keepalive_due = self
                .last_sent
                .is_none_or(|sent| sent.elapsed() >= KEEPALIVE_INTERVAL);
            self.stats
                .capture_micros
                .store(started.elapsed().as_micros() as u64, Ordering::Relaxed);
            if !changed && !keepalive_due {
                self.stats.static_skipped.fetch_add(1, Ordering::Relaxed);
                return true;
            }

            let frame = CapturedFrame {
                timestamp_ms: now_ms(),
                width,
                height,
                rgba,
            };
            match self.sink.try_send(frame) {
                Ok(()) => {
                    self.stats.frames.fetch_add(1, Ordering::Relaxed);
                    self.last_sent = Some(Instant::now());
                    true
                }
                Err(TrySendError::Full(_)) => {
                    self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                    true
                }
                Err(TrySendError::Disconnected(_)) => false,
            }
        }
    }

    /// 把像素坐标的区域换算成 monitor units（macOS 为 display points）。
    fn region_in_monitor_units(
        monitor: &Monitor,
        region: &DeskMateRegion,
    ) -> Result<CaptureRegion, String> {
        if region.x < 0 || region.y < 0 || region.width == 0 || region.height == 0 {
            return Err(INVALID_REGION.to_string());
        }
        // 缩放系数拿不到时按 1.0 处理，保证仍能录到画面。
        let scale = match monitor.scale_factor() {
            Ok(scale) if scale > 0.0 => scale,
            _ => 1.0,
        };
        let to_units = |value: u32| ((value as f32 / scale).round() as u32).max(1);
        let monitor_width = monitor.width().unwrap_or(u32::MAX);
        let monitor_height = monitor.height().unwrap_or(u32::MAX);
        let x = to_units(region.x as u32).min(monitor_width.saturating_sub(1));
        let y = to_units(region.y as u32).min(monitor_height.saturating_sub(1));
        let width = to_units(region.width).min(monitor_width - x);
        let height = to_units(region.height).min(monitor_height - y);
        Ok(CaptureRegion {
            x,
            y,
            width: width.max(1),
            height: height.max(1),
        })
    }

    /// 由 `DeskMateSource` 解析出采集目标，id 失效时统一报「已不可用」。
    fn resolve(source: &DeskMateSource) -> Result<CaptureTarget, String> {
        match source.kind {
            DeskMateSourceKind::Monitor => {
                let id = parse_id(&source.id)?;
                let monitors =
                    Monitor::all().map_err(|error| capture_error("枚举显示器失败", &error))?;
                monitors
                    .into_iter()
                    .find(|monitor| monitor.id().ok() == Some(id))
                    .map(CaptureTarget::Monitor)
                    .ok_or_else(unavailable)
            }
            DeskMateSourceKind::Window => {
                let id = parse_id(&source.id)?;
                let windows =
                    Window::all().map_err(|error| capture_error("枚举窗口失败", &error))?;
                windows
                    .into_iter()
                    .find(|window| window.id().ok() == Some(id))
                    .map(CaptureTarget::Window)
                    .ok_or_else(unavailable)
            }
            DeskMateSourceKind::Region => {
                let monitors =
                    Monitor::all().map_err(|error| capture_error("枚举显示器失败", &error))?;
                if let Ok(id) = source.id.trim().parse::<u32>() {
                    if let Some(found) = monitors
                        .iter()
                        .find(|monitor| monitor.id().ok() == Some(id))
                    {
                        return Ok(CaptureTarget::Monitor(found.clone()));
                    }
                }
                monitors
                    .iter()
                    .find(|monitor| monitor.is_primary().unwrap_or(false))
                    .or_else(|| monitors.first())
                    .cloned()
                    .map(CaptureTarget::Monitor)
                    .ok_or_else(unavailable)
            }
        }
    }

    fn parse_id(id: &str) -> Result<u32, String> {
        id.trim().parse::<u32>().map_err(|_| unavailable())
    }

    fn unavailable() -> String {
        UNAVAILABLE_SOURCE.to_string()
    }

    /// 记录致命错误；主动停止时不写入，避免正常停止被判定为失败。
    fn fail(error: &ErrorSlot, stop: &AtomicBool, message: String) {
        if !stop.load(Ordering::Relaxed) {
            *error.lock() = Some(message);
        }
    }

    fn monitor_entry(monitor: &Monitor) -> Option<DeskMateMonitor> {
        let id = monitor.id().ok()?;
        let width = monitor.width().ok()?;
        let height = monitor.height().ok()?;
        let name = monitor
            .friendly_name()
            .ok()
            .or_else(|| monitor.name().ok())
            .unwrap_or_else(|| format!("显示器 {id}"));
        Some(DeskMateMonitor {
            id: id.to_string(),
            name,
            width,
            height,
            is_primary: monitor.is_primary().unwrap_or(false),
            scale_factor: monitor.scale_factor().unwrap_or(1.0),
        })
    }

    fn window_entry(window: &Window) -> Option<DeskMateWindow> {
        let id = window.id().ok()?;
        let title = window.title().unwrap_or_default();
        if title.trim().is_empty() || window.is_minimized().unwrap_or(false) {
            return None;
        }
        let app_name = window.app_name().unwrap_or_default();
        // 排除本应用自身窗口，避免「自己看自己」。
        if is_self_app(&app_name) {
            return None;
        }
        Some(DeskMateWindow {
            id: id.to_string(),
            app_name,
            title,
            width: window.width().ok()?,
            height: window.height().ok()?,
        })
    }

    fn is_self_app(app_name: &str) -> bool {
        let lowered = app_name.to_lowercase();
        lowered.contains("reminder-app") || app_name.contains("定时提醒")
    }

    /// 区域源直接调用 `capture_region`，坐标基于显示器左上角。
    fn capture_region(monitor: &Monitor, region: &DeskMateRegion) -> Result<RgbaImage, String> {
        if region.x < 0 || region.y < 0 || region.width == 0 || region.height == 0 {
            return Err(INVALID_REGION.to_string());
        }
        monitor
            .capture_region(
                region.x as u32,
                region.y as u32,
                region.width,
                region.height,
            )
            .map_err(|error| capture_error("抓取屏幕区域失败", &error))
    }

    /// 按区域裁剪，区域超出画面时收敛到画面内。
    fn crop_region(image: RgbaImage, region: Option<&DeskMateRegion>) -> Result<RgbaImage, String> {
        let Some(region) = region else {
            return Ok(image);
        };
        if region.x < 0 || region.y < 0 || region.width == 0 || region.height == 0 {
            return Err(INVALID_REGION.to_string());
        }
        let (width, height) = image.dimensions();
        let x = (region.x as u32).min(width.saturating_sub(1));
        let y = (region.y as u32).min(height.saturating_sub(1));
        let crop_width = region.width.min(width - x);
        let crop_height = region.height.min(height - y);
        if crop_width == 0 || crop_height == 0 {
            return Err(INVALID_REGION.to_string());
        }
        Ok(image::imageops::crop_imm(&image, x, y, crop_width, crop_height).to_image())
    }

    fn now_ms() -> i64 {
        chrono::Utc::now().timestamp_millis()
    }

    /// 采集失败文案：macOS 追加屏幕录制权限指引。
    #[cfg(target_os = "macos")]
    fn capture_error(context: &str, error: &impl std::fmt::Display) -> String {
        format!(
            "{context}：{error}（请检查「系统设置 → 隐私与安全性 → 屏幕录制」中的屏幕录制权限后重试）"
        )
    }

    #[cfg(target_os = "windows")]
    fn capture_error(context: &str, error: &impl std::fmt::Display) -> String {
        format!("{context}：{error}")
    }
}

// 采集内核尚未被命令层接线，先忽略「导出未使用」告警（Task 3 接入后自然消失）。
#[allow(unused_imports)]
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use platform::{list_sources, preview_source, start_capture};

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod unsupported {
    use std::sync::mpsc::SyncSender;

    use super::super::model::{CaptureConfig, CapturedFrame, DeskMateSource, DeskMateSources};
    use super::{CaptureHandle, UNSUPPORTED_PLATFORM};

    fn unsupported<T>() -> Result<T, String> {
        Err(UNSUPPORTED_PLATFORM.to_string())
    }

    pub fn list_sources() -> Result<DeskMateSources, String> {
        unsupported()
    }

    pub fn preview_source(_source: &DeskMateSource, _max_width: u32) -> Result<String, String> {
        unsupported()
    }

    pub fn start_capture(
        _config: CaptureConfig,
        _sink: SyncSender<CapturedFrame>,
    ) -> Result<CaptureHandle, String> {
        unsupported()
    }
}

// 采集内核尚未被命令层接线，先忽略「导出未使用」告警（Task 3 接入后自然消失）。
#[allow(unused_imports)]
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub use unsupported::{list_sources, preview_source, start_capture};

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_frame(width: u32, height: u32, value: u8) -> Vec<u8> {
        vec![value; (width * height * 4) as usize]
    }

    #[test]
    fn compute_output_size_scales_down_without_upscaling() {
        assert_eq!(compute_output_size(1920, 1080, 720), (1280, 720));
        assert_eq!(compute_output_size(3840, 2160, 1080), (1920, 1080));
        // 目标高度大于源高度时不放大。
        assert_eq!(compute_output_size(1280, 720, 1080), (1280, 720));
    }

    #[test]
    fn compute_output_size_forces_even_and_minimum() {
        let (width, height) = compute_output_size(1921, 1081, 720);
        assert_eq!((width, height), (1278, 720));
        let (width, height) = compute_output_size(1920, 1080, 719);
        assert_eq!((width, height), (1278, 718));
        // 极小尺寸收敛到 2 且仍为偶数。
        assert_eq!(compute_output_size(1, 1, 720), (2, 2));
        assert_eq!(compute_output_size(3, 3, 2), (2, 2));
        assert_eq!(compute_output_size(2, 2, 1080), (2, 2));
    }

    #[test]
    fn static_detector_skips_identical_frames() {
        let mut detector = StaticDetector::new();
        let frame = solid_frame(320, 180, 40);
        assert!(detector.observe(&frame, 320, 180), "首帧必须发送");
        assert!(!detector.observe(&frame, 320, 180), "重复帧应判定为静止");
    }

    #[test]
    fn static_detector_detects_large_changes() {
        let mut detector = StaticDetector::new();
        let mut frame = solid_frame(320, 180, 40);
        assert!(detector.observe(&frame, 320, 180));
        // 改动左侧 10% 宽度。
        for y in 0..180u32 {
            for x in 0..32u32 {
                let index = ((y * 320 + x) * 4) as usize;
                frame[index] = 200;
            }
        }
        assert!(detector.observe(&frame, 320, 180), "大范围变化必须发送");
        assert!(!detector.observe(&frame, 320, 180));
    }

    #[test]
    fn static_detector_samples_grid_on_large_frames() {
        let (width, height) = (3840u32, 2160u32);
        let mut detector = StaticDetector::new();
        let mut frame = solid_frame(width, height, 20);
        assert!(detector.observe(&frame, width, height));
        assert!(!detector.observe(&frame, width, height));
        for y in 0..height {
            for x in 0..384u32 {
                let index = ((y * width + x) * 4) as usize;
                frame[index] = 220;
            }
        }
        assert!(detector.observe(&frame, width, height));
        assert!(!detector.observe(&frame, width, height));
    }

    #[test]
    fn static_detector_treats_invalid_input_as_changed() {
        let mut detector = StaticDetector::new();
        assert!(detector.observe(&[], 0, 0));
        assert!(detector.observe(&[0, 0, 0], 320, 180));
    }
}
