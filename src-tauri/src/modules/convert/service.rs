//! 转换服务：串行任务队列、多步执行、进度与取消、输出路径分配、设置持久化。
//!
//! 队列一次只执行一个条目：`ensure_worker` 用 `compare_exchange` 保证只有一个
//! worker，队列空时自行退出；新任务入队后再次唤醒。

use super::engine::{CommandSpec, ConvertEngine, EngineInfo, ProgressKind, StepRequest};
use super::format::{detect_format, format_by_id, FORMATS};
use super::installer::{
    current_package, packages_for, DownloadPreference, EngineInstallProgress, Installer,
};
use super::planner::{plan_route, PlannedStep};
use crate::db::Db;
use crate::models::now_ms;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

/// 状态变化事件（完整 `ConvertState`）
pub const EVENT_STATE_CHANGED: &str = "convert:state-changed";
/// 单项进度事件（高频，节流后发送）
pub const EVENT_ITEM_PROGRESS: &str = "convert:item-progress";
/// 引擎安装进度事件（载荷为 `installer::EngineInstallProgress`）
pub const EVENT_ENGINE_PROGRESS: &str = "convert:engine-progress";

const STATUS_QUEUED: &str = "queued";
const STATUS_RUNNING: &str = "running";
const STATUS_DONE: &str = "done";
const STATUS_FAILED: &str = "failed";
const STATUS_CANCELLED: &str = "cancelled";

const OUTPUT_MODE_SOURCE: &str = "source";
const OUTPUT_MODE_CUSTOM: &str = "custom";

const OUTPUT_SUFFIX: &str = "_转换";
/// 重名时最多尝试的后缀次数
const MAX_OUTPUT_ATTEMPTS: usize = 1000;
const DEFAULT_IMAGE_QUALITY: u8 = 90;
/// 内存中保留的任务数
const MAX_JOBS: usize = 20;

const KEY_OUTPUT_MODE: &str = "convert_output_mode";
const KEY_OUTPUT_DIR: &str = "convert_output_dir";
const KEY_IMAGE_QUALITY: &str = "convert_image_quality";
const KEY_DOWNLOAD_SOURCE: &str = "convert_download_source";
/// 下载源默认值：自动（镜像优先，失败回退官方）
const DEFAULT_DOWNLOAD_SOURCE: &str = "auto";

/// 多步转换的中间产物目录名（位于数据目录下）
const TMP_DIR_NAME: &str = "convert-tmp";
/// 应用内托管引擎根目录名（位于数据目录下）
const ENGINES_DIR_NAME: &str = "engines";
/// 内置图片引擎 id
const ENGINE_NATIVE: &str = "native";
/// macOS 系统图像引擎 id
const ENGINE_SIPS: &str = "sips";
/// 引擎目录的固定展示顺序
const CATALOG_ENGINE_IDS: [&str; 5] = [ENGINE_NATIVE, ENGINE_SIPS, "ffmpeg", "magick", "soffice"];
/// 安装进度的终态阶段（与 `installer` 的阶段名一致）
const INSTALL_PHASE_DONE: &str = "done";
const INSTALL_PHASE_CANCELLED: &str = "cancelled";
const INSTALL_PHASE_FAILED: &str = "failed";
/// 安装成功后仍探测不到引擎时的重试间隔
const PROBE_RETRY_DELAY: Duration = Duration::from_millis(300);
/// 引擎来源标识
const ENGINE_SOURCE_BUILTIN: &str = "builtin";
const ENGINE_SOURCE_MANAGED: &str = "managed";
const ENGINE_SOURCE_SYSTEM: &str = "system";
const ENGINE_SOURCE_MISSING: &str = "missing";
/// macOS ImageMagick 便携包依赖 libomp，不提供应用内安装的原因
const MAGICK_MACOS_UNSUPPORTED: &str =
    "macOS 官方便携包依赖 libomp，暂不支持应用内安装；请使用 Homebrew 安装，或使用内置 macOS 图像引擎";
/// 同一项进度事件的最小间隔
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// 取消检查间隔
const CANCEL_POLL: Duration = Duration::from_millis(100);
/// 失败时附带的 stderr 尾部长度
const STDERR_TAIL_CHARS: usize = 400;
/// 等待子进程 stderr 读完的上限（有常驻守护进程持有管道时不至于卡住队列）
const STDERR_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
const CANCELLED_MESSAGE: &str = "已取消该转换";

// ---------------- DTO ----------------

/// 目标格式（前端下拉与置灰依据）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertFormat {
    pub id: String,
    pub display_name: String,
    pub category: String,
    pub extensions: Vec<String>,
    pub writable: bool,
    /// 能把该格式作为输出写出的引擎，按引擎注册顺序
    pub engine_ids: Vec<String>,
}

/// 任务中的单个文件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertItem {
    pub id: String,
    pub source_path: String,
    pub source_name: String,
    pub from_format: Option<String>,
    /// queued | running | done | failed | cancelled
    pub status: String,
    /// 0..1
    pub progress: f64,
    pub output_path: Option<String>,
    pub error: Option<String>,
}

/// 一次批量转换任务。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertJob {
    pub id: String,
    pub target_format: String,
    pub created_at: i64,
    pub items: Vec<ConvertItem>,
}

/// 转换设置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertSettings {
    /// source | custom
    pub output_mode: String,
    pub output_dir: Option<String>,
    /// 1..100
    pub image_quality: u8,
    /// auto | official | mirror
    pub download_source: String,
}

/// 某个目标格式对一批源文件的可转换性。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertTargetCheck {
    pub format_id: String,
    pub supported: bool,
    /// 不可用原因（中文，如「需安装 LibreOffice」）
    pub reason: Option<String>,
}

/// 引擎目录中的一项（设置「转换引擎」分区）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineCatalogEntry {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub available: bool,
    pub version: Option<String>,
    /// builtin | managed | system | missing
    pub source: String,
    pub managed_version: Option<String>,
    pub installed_bytes: Option<u64>,
    pub package_version: Option<String>,
    pub package_size: Option<u64>,
    pub platform: Option<String>,
    pub license: Option<String>,
    pub source_url: Option<String>,
    pub installable: bool,
    pub unsupported_reason: Option<String>,
    pub installing: bool,
}

/// 模块完整状态。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertState {
    pub engines: Vec<EngineInfo>,
    pub formats: Vec<ConvertFormat>,
    pub settings: ConvertSettings,
    pub jobs: Vec<ConvertJob>,
}

/// 单项进度事件载荷。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ItemProgressPayload<'a> {
    job_id: &'a str,
    item_id: &'a str,
    progress: f64,
}

// ---------------- 服务 ----------------

pub struct ConvertService {
    db: Arc<Db>,
    data_dir: PathBuf,
    engines: Vec<Box<dyn ConvertEngine>>,
    engine_infos: RwLock<Vec<EngineInfo>>,
    /// 应用内托管的引擎（`data_dir/engines`），优先于系统 PATH
    installer: Installer,
    jobs: Mutex<Vec<ConvertJob>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// 正在执行转换的引擎 id（供卸载保护判断）
    active_engine: Mutex<Option<String>>,
    /// 进行中的引擎安装：engineId → 取消令牌（存在即在安装）
    installing: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// 当前安装的 engineId（全局只允许一个安装）
    install_lock: Mutex<Option<String>>,
    worker_running: AtomicBool,
}

impl ConvertService {
    pub fn new(db: Arc<Db>, data_dir: PathBuf) -> Self {
        let engines = super::engines::all_engines();
        let installer = Installer::new(data_dir.join(ENGINES_DIR_NAME));
        let engine_infos: Vec<EngineInfo> = engines
            .iter()
            .map(|engine| {
                let managed = resolve_managed_binary(&installer, engine.id());
                engine_info(engine.as_ref(), managed.as_deref())
            })
            .collect();
        let _ = std::fs::create_dir_all(data_dir.join(TMP_DIR_NAME));
        Self {
            db,
            data_dir,
            engines,
            engine_infos: RwLock::new(engine_infos),
            installer,
            jobs: Mutex::new(Vec::new()),
            cancels: Mutex::new(HashMap::new()),
            active_engine: Mutex::new(None),
            installing: Mutex::new(HashMap::new()),
            install_lock: Mutex::new(None),
            worker_running: AtomicBool::new(false),
        }
    }

    fn tmp_root(&self) -> PathBuf {
        self.data_dir.join(TMP_DIR_NAME)
    }

    /// 该引擎的托管二进制路径（已安装且文件存在时返回）。
    fn managed_binary(&self, engine_id: &str) -> Option<PathBuf> {
        resolve_managed_binary(&self.installer, engine_id)
    }

    /// 卸载前的保护检查：内置引擎与运行中的引擎不可卸载。
    pub fn ensure_can_uninstall(&self, engine_id: &str) -> Result<(), String> {
        if self.active_engine.lock().as_deref() == Some(engine_id) {
            return Err("有转换任务正在使用该引擎，请稍后再试".to_string());
        }
        if engine_id == ENGINE_NATIVE {
            return Err("内置引擎无需卸载".to_string());
        }
        Ok(())
    }

    /// 测试用：直接设置运行中引擎。
    #[cfg(test)]
    pub(crate) fn set_active_engine_for_test(&self, engine_id: Option<&str>) {
        *self.active_engine.lock() = engine_id.map(str::to_string);
    }

    // ---------------- 引擎目录与安装 ----------------

    /// 该引擎当前是否正在安装。
    fn is_engine_installing(&self, engine_id: &str) -> bool {
        self.installing.lock().contains_key(engine_id)
    }

    /// 引擎目录：内置引擎与外部引擎，按 native / sips / ffmpeg / magick / soffice 排序。
    pub fn engine_catalog(&self) -> Vec<EngineCatalogEntry> {
        let infos = self.engine_infos.read().clone();
        CATALOG_ENGINE_IDS
            .iter()
            .map(|engine_id| {
                let info = infos.iter().find(|info| info.id == *engine_id);
                let available = info.is_some_and(|info| info.available);
                let version = info.and_then(|info| info.version.clone());
                let installing = self.is_engine_installing(engine_id);
                let display_name = engine_display_label(engine_id).to_string();
                let description = engine_description(engine_id).to_string();
                if *engine_id == ENGINE_NATIVE {
                    return EngineCatalogEntry {
                        id: (*engine_id).to_string(),
                        display_name,
                        description,
                        available: true,
                        version: Some("built-in".to_string()),
                        source: ENGINE_SOURCE_BUILTIN.to_string(),
                        managed_version: None,
                        installed_bytes: None,
                        package_version: None,
                        package_size: None,
                        platform: None,
                        license: None,
                        source_url: None,
                        installable: false,
                        unsupported_reason: Some("内置引擎，无需安装".to_string()),
                        installing: false,
                    };
                }
                let package = current_package(engine_id);
                let managed = self.installer.is_managed(engine_id);
                let source = if managed {
                    ENGINE_SOURCE_MANAGED
                } else if available {
                    ENGINE_SOURCE_SYSTEM
                } else {
                    ENGINE_SOURCE_MISSING
                };
                EngineCatalogEntry {
                    id: (*engine_id).to_string(),
                    display_name,
                    description,
                    available,
                    version,
                    source: source.to_string(),
                    managed_version: self.installer.installed_version(engine_id),
                    installed_bytes: self.installer.managed_size(engine_id),
                    package_version: package.map(|package| package.version.to_string()),
                    package_size: package.map(|package| package.size),
                    platform: package.map(|package| package.platform.to_string()),
                    license: package.map(|package| package.license.to_string()),
                    source_url: package.map(|package| package.source_url.to_string()),
                    installable: package.is_some(),
                    unsupported_reason: unavailable_reason(engine_id, available, package.is_some()),
                    installing,
                }
            })
            .collect()
    }

    /// 安装前置校验（纯状态检查，便于单测）：同一时刻只允许一个引擎安装。
    fn install_guard(&self, engine_id: &str) -> Result<(), String> {
        if engine_id == ENGINE_NATIVE {
            return Err("内置引擎无需安装".to_string());
        }
        if current_package(engine_id).is_none() {
            return Err("当前平台暂不支持安装该引擎，请使用系统安装".to_string());
        }
        if self.is_engine_installing(engine_id) {
            return Err("该引擎正在安装".to_string());
        }
        match self.install_lock.lock().as_deref() {
            Some(current) if current == engine_id => Err("该引擎正在安装".to_string()),
            Some(_) => Err("正在安装其它引擎，请稍后再试".to_string()),
            None => Ok(()),
        }
    }

    /// 启动后台安装：下载 → 校验 → 解压 → 安装，进度通过 `convert:engine-progress` 推送，
    /// 结束后自动重新探测并广播 `convert:state-changed`。
    pub fn start_engine_install(
        self: &Arc<Self>,
        app: &AppHandle,
        engine_id: &str,
    ) -> Result<(), String> {
        self.install_guard(engine_id)?;
        let Some(package) = current_package(engine_id) else {
            return Err("当前平台暂不支持安装该引擎，请使用系统安装".to_string());
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let preference = DownloadPreference::from_str(&self.settings().download_source);
        {
            self.installing
                .lock()
                .insert(engine_id.to_string(), Arc::clone(&cancel));
            *self.install_lock.lock() = Some(engine_id.to_string());
        }

        let service = Arc::clone(self);
        let handle = app.clone();
        let engine_id = engine_id.to_string();
        tauri::async_runtime::spawn(async move {
            let installer = service.installer.clone();
            let app_for_progress = handle.clone();
            let last_phase = Arc::new(Mutex::new(String::new()));
            let phase_sink = Arc::clone(&last_phase);
            let result = installer
                .install(package, preference, Arc::clone(&cancel), move |progress| {
                    // 终态进度由收尾阶段在重新探测之后统一发送，避免前端先拿到旧目录
                    if is_terminal_install_phase(&progress.phase) {
                        return;
                    }
                    *phase_sink.lock() = progress.phase.clone();
                    let _ = app_for_progress.emit(EVENT_ENGINE_PROGRESS, progress);
                })
                .await;
            let cancelled = cancel.load(Ordering::SeqCst);
            let last_phase = last_phase.lock().clone();
            service
                .finish_engine_install(&handle, &engine_id, result, cancelled, &last_phase)
                .await;
        });
        Ok(())
    }

    /// 安装任务结束后的收尾：先重新探测（必要时重试一次），再补发终态进度、
    /// 释放安装锁并广播状态，保证前端收到终态时引擎目录已刷新。
    async fn finish_engine_install(
        &self,
        app: &AppHandle,
        engine_id: &str,
        result: Result<(), String>,
        cancelled: bool,
        last_phase: &str,
    ) {
        let (phase, error) = install_terminal_phase(&result, cancelled);
        let retry = result.is_ok();
        self.detect_engine_after_install(engine_id, retry).await;
        if last_phase != phase {
            let _ = app.emit(
                EVENT_ENGINE_PROGRESS,
                terminal_progress(engine_id, phase, error),
            );
        }
        self.release_install(engine_id);
        self.emit_state(app);
    }

    /// 安装后重新探测全部引擎；成功安装但该引擎仍不可用时等待片刻再探测一次。
    async fn detect_engine_after_install(&self, engine_id: &str, retry: bool) {
        self.detect_engines();
        if !retry || self.is_engine_available(engine_id) {
            return;
        }
        tokio::time::sleep(PROBE_RETRY_DELAY).await;
        self.detect_engines();
    }

    /// 该引擎当前是否可用（读取探测缓存，不触发探测）。
    fn is_engine_available(&self, engine_id: &str) -> bool {
        self.engine_infos
            .read()
            .iter()
            .any(|info| info.id == engine_id && info.available)
    }

    /// 清理安装状态：移出 installing 并释放全局安装锁。
    fn release_install(&self, engine_id: &str) {
        self.installing.lock().remove(engine_id);
        let mut lock = self.install_lock.lock();
        if lock.as_deref() == Some(engine_id) {
            *lock = None;
        }
    }

    /// 取消进行中的安装（置取消令牌，后台任务负责清理临时文件）。
    pub fn cancel_engine_install(&self, engine_id: &str) -> Result<(), String> {
        match self.installing.lock().get(engine_id) {
            Some(cancel) => {
                cancel.store(true, Ordering::SeqCst);
                Ok(())
            }
            None => Err("该引擎当前没有进行中的安装".to_string()),
        }
    }

    /// 卸载应用内托管的引擎并重新探测；事件由命令层广播。
    pub fn uninstall_engine(&self, engine_id: &str) -> Result<(), String> {
        self.ensure_can_uninstall(engine_id)?;
        if self.is_engine_installing(engine_id) {
            return Err("该引擎正在安装，请稍后再试".to_string());
        }
        self.installer.uninstall(engine_id)?;
        self.detect_engines();
        Ok(())
    }

    pub fn state(&self) -> ConvertState {
        ConvertState {
            engines: self.engine_infos.read().clone(),
            formats: formats_of(&self.engines),
            settings: self.settings(),
            jobs: self.jobs.lock().clone(),
        }
    }

    pub fn emit_state(&self, app: &AppHandle) {
        self.emit_state_opt(Some(app));
    }

    /// 事件发射可选：`None` 时不发事件（测试路径与服务内部复用）。
    fn emit_state_opt(&self, app: Option<&AppHandle>) {
        if let Some(app) = app {
            let _ = app.emit(EVENT_STATE_CHANGED, self.state());
        }
    }

    /// 重新探测全部引擎并刷新缓存。
    pub fn detect_engines(&self) -> ConvertState {
        let infos: Vec<EngineInfo> = self
            .engines
            .iter()
            .map(|engine| {
                let managed = self.managed_binary(engine.id());
                engine_info(engine.as_ref(), managed.as_deref())
            })
            .collect();
        *self.engine_infos.write() = infos;
        self.state()
    }

    /// 检查每个可写目标格式能否转换全部源文件；顺序与格式目录一致。
    pub fn check_targets(&self, paths: &[String]) -> Vec<ConvertTargetCheck> {
        let available = self.available_engine_ids();
        let available_refs: Vec<&str> = available.iter().map(String::as_str).collect();
        formats_of(&self.engines)
            .into_iter()
            .filter(|format| format.writable)
            .map(|format| {
                let reason = target_block_reason(paths, &format, &available_refs);
                ConvertTargetCheck {
                    format_id: format.id,
                    supported: reason.is_none(),
                    reason,
                }
            })
            .collect()
    }

    fn available_engine_ids(&self) -> Vec<String> {
        self.engine_infos
            .read()
            .iter()
            .filter(|info| info.available)
            .map(|info| info.id.clone())
            .collect()
    }

    // ---------------- 设置 ----------------

    pub fn settings(&self) -> ConvertSettings {
        read_settings(&self.db)
    }

    /// 逐字段校验后写回，返回最新设置。
    pub fn update_settings(&self, patch: &serde_json::Value) -> Result<ConvertSettings, String> {
        let Some(object) = patch.as_object() else {
            return Err("设置参数格式不正确".to_string());
        };
        if let Some(value) = object.get("outputMode") {
            let mode = value
                .as_str()
                .ok_or_else(|| "输出位置设置无效".to_string())?;
            if mode != OUTPUT_MODE_SOURCE && mode != OUTPUT_MODE_CUSTOM {
                return Err("输出位置只能是「源目录」或「自定义目录」".to_string());
            }
            self.write_setting(KEY_OUTPUT_MODE, mode)?;
        }
        if let Some(value) = object.get("outputDir") {
            let dir = match value {
                serde_json::Value::Null => None,
                other => Some(
                    other
                        .as_str()
                        .ok_or_else(|| "输出目录无效".to_string())?
                        .trim()
                        .to_string(),
                ),
            };
            self.write_setting(KEY_OUTPUT_DIR, dir.as_deref().unwrap_or(""))?;
        }
        if let Some(value) = object.get("imageQuality") {
            let quality = value
                .as_i64()
                .filter(|value| (1..=100).contains(value))
                .ok_or_else(|| "图片质量需在 1–100 之间".to_string())?;
            self.write_setting(KEY_IMAGE_QUALITY, &quality.to_string())?;
        }
        if let Some(value) = object.get("downloadSource") {
            let raw = value.as_str().ok_or_else(|| "下载源设置无效".to_string())?;
            let preference = parse_download_source(raw)
                .ok_or_else(|| "下载源只能是「自动」「官方源」或「国内镜像」".to_string())?;
            self.write_setting(KEY_DOWNLOAD_SOURCE, preference.as_str())?;
        }
        Ok(self.settings())
    }

    fn write_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.db
            .write_setting(key, value)
            .map_err(|error| format!("保存设置失败：{error}"))
    }

    // ---------------- 任务生命周期 ----------------

    /// 校验路径与目标格式后入队，并唤醒 worker。
    pub fn enqueue(
        self: &Arc<Self>,
        app: &AppHandle,
        paths: Vec<String>,
        target_format: String,
    ) -> Result<ConvertJob, String> {
        let job = self.push_job(paths, &target_format, Some(app))?;
        self.ensure_worker(app);
        Ok(job)
    }

    /// 校验并入队（不唤醒 worker）。
    fn push_job(
        &self,
        paths: Vec<String>,
        target_format: &str,
        app: Option<&AppHandle>,
    ) -> Result<ConvertJob, String> {
        let target = format_by_id(target_format)
            .filter(|def| def.writable)
            .ok_or_else(|| "不支持的目标格式".to_string())?;
        if paths.is_empty() {
            return Err("请先添加要转换的文件".to_string());
        }
        let available = self.available_engine_ids();
        let available_refs: Vec<&str> = available.iter().map(String::as_str).collect();

        let mut items = Vec::with_capacity(paths.len());
        for path in paths {
            items.push(build_item(&path, target.id, &available_refs));
        }

        let job = ConvertJob {
            id: uuid::Uuid::new_v4().to_string(),
            target_format: target.id.to_string(),
            created_at: now_ms(),
            items,
        };
        {
            let mut jobs = self.jobs.lock();
            jobs.insert(0, job.clone());
            jobs.truncate(MAX_JOBS);
        }
        self.emit_state_opt(app);
        Ok(job)
    }

    /// 取消排队或运行中的单项。
    pub fn cancel_item(&self, app: &AppHandle, job_id: &str, item_id: &str) -> Result<(), String> {
        // 先确认任务项存在，避免为不存在的条目留下取消标记
        let status = {
            let jobs = self.jobs.lock();
            let job = jobs
                .iter()
                .find(|job| job.id == job_id)
                .ok_or_else(|| "任务不存在".to_string())?;
            let item = job
                .items
                .iter()
                .find(|item| item.id == item_id)
                .ok_or_else(|| "任务项不存在".to_string())?;
            item.status.clone()
        };
        let flag = {
            let mut cancels = self.cancels.lock();
            cancels
                .entry(item_id.to_string())
                .or_insert_with(|| Arc::new(AtomicBool::new(false)))
                .clone()
        };
        flag.store(true, Ordering::SeqCst);
        if status != STATUS_QUEUED {
            return Ok(());
        }

        let mut cancelled = false;
        {
            let mut jobs = self.jobs.lock();
            if let Some(item) = jobs
                .iter_mut()
                .find(|job| job.id == job_id)
                .and_then(|job| job.items.iter_mut().find(|item| item.id == item_id))
            {
                if item.status == STATUS_QUEUED {
                    item.status = STATUS_CANCELLED.to_string();
                    item.error = None;
                    cancelled = true;
                }
            }
        }
        if cancelled {
            self.emit_state_opt(Some(app));
        }
        Ok(())
    }

    /// 移除全部条目都已结束的任务。
    pub fn clear_finished(&self) {
        self.jobs
            .lock()
            .retain(|job| job.items.iter().any(|item| is_active(&item.status)));
    }

    fn update_item(&self, job_id: &str, item_id: &str, apply: impl FnOnce(&mut ConvertItem)) {
        let mut jobs = self.jobs.lock();
        if let Some(job) = jobs.iter_mut().find(|job| job.id == job_id) {
            if let Some(item) = job.items.iter_mut().find(|item| item.id == item_id) {
                apply(item);
            }
        }
    }

    fn set_item_progress(&self, job_id: &str, item_id: &str, progress: f64) {
        self.update_item(job_id, item_id, |item| item.progress = progress);
    }

    fn item_snapshot(&self, job_id: &str, item_id: &str) -> Option<ItemSnapshot> {
        let jobs = self.jobs.lock();
        let job = jobs.iter().find(|job| job.id == job_id)?;
        let item = job.items.iter().find(|item| item.id == item_id)?;
        Some(ItemSnapshot {
            source_path: item.source_path.clone(),
            from_format: item.from_format.clone(),
            target_format: job.target_format.clone(),
        })
    }

    fn next_queued(&self) -> Option<(String, String)> {
        let jobs = self.jobs.lock();
        jobs.iter().find_map(|job| {
            job.items
                .iter()
                .find(|item| item.status == STATUS_QUEUED)
                .map(|item| (job.id.clone(), item.id.clone()))
        })
    }

    // ---------------- 队列 worker ----------------

    /// 启动 worker；已有 worker 时直接返回。
    fn ensure_worker(self: &Arc<Self>, app: &AppHandle) {
        if self
            .worker_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let service = Arc::clone(self);
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            service.run_worker(Some(&handle)).await;
        });
    }

    async fn run_worker(&self, app: Option<&AppHandle>) {
        loop {
            let Some((job_id, item_id)) = self.next_queued() else {
                self.worker_running.store(false, Ordering::SeqCst);
                // 与入队竞争时补一次，避免任务留在队列里没有 worker
                if self.next_queued().is_some()
                    && self
                        .worker_running
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    continue;
                }
                return;
            };
            self.run_item(app, &job_id, &item_id).await;
        }
    }

    /// 处理队列中剩余的全部排队项（测试用：不带 AppHandle，不发事件）。
    #[cfg(test)]
    pub(crate) async fn drain_queue_for_test(&self) {
        self.run_worker(None).await;
    }

    /// 校验并入队但不启动 worker，供测试直接驱动队列。
    #[cfg(test)]
    pub(crate) fn enqueue_for_test(
        &self,
        paths: Vec<String>,
        target_format: &str,
    ) -> Result<ConvertJob, String> {
        self.push_job(paths, target_format, None)
    }

    async fn run_item(&self, app: Option<&AppHandle>, job_id: &str, item_id: &str) {
        let Some(snapshot) = self.item_snapshot(job_id, item_id) else {
            return;
        };
        let Some(from_format) = snapshot.from_format.clone() else {
            self.update_item(job_id, item_id, |item| {
                item.status = STATUS_FAILED.to_string();
                item.error = Some("无法识别文件格式".to_string());
            });
            self.emit_state_opt(app);
            return;
        };

        self.update_item(job_id, item_id, |item| {
            item.status = STATUS_RUNNING.to_string();
            item.progress = 0.0;
            item.error = None;
        });
        self.emit_state_opt(app);

        let cancel = {
            let mut cancels = self.cancels.lock();
            cancels
                .entry(item_id.to_string())
                .or_insert_with(|| Arc::new(AtomicBool::new(false)))
                .clone()
        };
        cancel.store(false, Ordering::SeqCst);

        let work_dir = self.tmp_root().join(job_id).join(item_id);
        let _ = std::fs::create_dir_all(&work_dir);
        let settings = self.settings();
        let task = ItemTask {
            source: Path::new(&snapshot.source_path),
            from: &from_format,
            target: &snapshot.target_format,
            work_dir: &work_dir,
            settings: &settings,
            cancel: cancel.as_ref(),
        };
        let mut tracker = ProgressTracker::new(self, app, job_id, item_id);

        match self.execute(&task, &mut tracker).await {
            Ok(output) => {
                tracker.finish();
                let output_text = output.to_string_lossy().to_string();
                self.update_item(job_id, item_id, |item| {
                    item.status = STATUS_DONE.to_string();
                    item.progress = 1.0;
                    item.output_path = Some(output_text);
                    item.error = None;
                });
            }
            Err(message) => {
                if cancel.load(Ordering::SeqCst) {
                    self.update_item(job_id, item_id, |item| {
                        item.status = STATUS_CANCELLED.to_string();
                        item.error = None;
                    });
                } else {
                    self.update_item(job_id, item_id, |item| {
                        item.status = STATUS_FAILED.to_string();
                        item.error = Some(message);
                    });
                }
            }
        }

        let _ = std::fs::remove_dir_all(&work_dir);
        self.cancels.lock().remove(item_id);
        self.emit_state_opt(app);
    }

    /// 执行整条路线：首步读源文件，末步写到分配的输出路径。
    async fn execute(
        &self,
        task: &ItemTask<'_>,
        tracker: &mut ProgressTracker<'_>,
    ) -> Result<PathBuf, String> {
        let result = self.execute_route(task, tracker).await;
        // 路线结束或失败后清空运行中引擎
        *self.active_engine.lock() = None;
        result
    }

    async fn execute_route(
        &self,
        task: &ItemTask<'_>,
        tracker: &mut ProgressTracker<'_>,
    ) -> Result<PathBuf, String> {
        let available = self.available_engine_ids();
        let available_refs: Vec<&str> = available.iter().map(String::as_str).collect();
        let route = plan_route(task.from, task.target, &available_refs).ok_or_else(|| {
            format!(
                "暂不支持 {} → {}，请安装对应引擎或更换目标格式",
                task.from, task.target
            )
        })?;
        let total = route.len().max(1);
        let mut current = task.source.to_path_buf();
        for (index, step) in route.iter().enumerate() {
            if task.cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_MESSAGE.to_string());
            }
            tracker.segment(index, total);
            let output = if index + 1 == total {
                allocate_output(task.source, &step.to, task.settings)?
            } else {
                task.work_dir.join(format!(
                    "step{}.{}",
                    index + 1,
                    step.to.to_ascii_lowercase()
                ))
            };
            let engine = self
                .engines
                .iter()
                .find(|engine| engine.id().eq_ignore_ascii_case(&step.engine))
                .ok_or_else(|| format!("未找到引擎 {}", step.engine))?;
            // 该引擎开始工作：标记为运行中（供卸载保护）
            *self.active_engine.lock() = Some(engine.id().to_string());
            let managed = self.managed_binary(engine.id());
            let request = StepRequest {
                from: step.from.as_str(),
                to: step.to.as_str(),
                input: &current,
                output: &output,
                work_dir: task.work_dir,
                image_quality: task.settings.image_quality,
                program: managed.as_deref(),
            };
            match engine.command(&request) {
                Some(Ok(spec)) => {
                    self.run_external(
                        task,
                        engine.display_name(),
                        spec,
                        &current,
                        &output,
                        tracker,
                    )
                    .await?;
                }
                Some(Err(error)) => return Err(error),
                None => {
                    self.run_in_process(task, step, &current, &output, tracker)
                        .await?;
                }
            }
            current = output;
        }
        Ok(current)
    }

    /// 进程外引擎：启动子进程，解析进度，取消时 kill。
    async fn run_external(
        &self,
        task: &ItemTask<'_>,
        engine_label: &str,
        spec: CommandSpec,
        input: &Path,
        output: &Path,
        tracker: &mut ProgressTracker<'_>,
    ) -> Result<(), String> {
        let mut command = tokio::process::Command::new(&spec.program);
        command
            .args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // 0x0800_0000 = CREATE_NO_WINDOW：转换时不弹出控制台窗口
            command.as_std_mut().creation_flags(0x0800_0000);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动 {engine_label}：{error}"))?;

        let duration = if spec.progress == ProgressKind::Ffmpeg {
            super::engines::ffmpeg::ffprobe_duration(input)
        } else {
            None
        };
        tracker.step(
            if spec.progress == ProgressKind::Instant {
                0.0
            } else {
                0.2
            },
            true,
        );

        let mut stderr_handle = child.stderr.take().map(|mut stderr| {
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let _ = stderr.read_to_end(&mut buffer).await;
                buffer
            })
        });
        let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel::<f64>();
        let want_progress = spec.progress == ProgressKind::Ffmpeg;
        let stdout_handle = child.stdout.take().map(|stdout| {
            let tx = progress_tx.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if !want_progress {
                        continue;
                    }
                    if let Some(micros) = parse_out_time(&line) {
                        let _ = tx.send(micros);
                    }
                }
            })
        });
        drop(progress_tx);

        let mut ticker = tokio::time::interval(CANCEL_POLL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut status = None;
        let mut cancelled = false;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if task.cancel.load(Ordering::SeqCst) {
                        cancelled = true;
                        break;
                    }
                    match child.try_wait() {
                        Ok(Some(exit)) => {
                            status = Some(exit);
                            break;
                        }
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
                Some(micros) = progress_rx.recv() => {
                    if let Some(duration) = duration.filter(|value| *value > 0.0) {
                        let ratio = (micros / 1_000_000.0 / duration).clamp(0.0, 1.0);
                        tracker.step(0.2 + 0.75 * ratio, false);
                    }
                }
            }
        }

        if cancelled {
            let _ = child.kill().await;
            let _ = child.wait().await;
            if let Some(handle) = stdout_handle {
                handle.abort();
            }
            if let Some(handle) = stderr_handle.take() {
                handle.abort();
            }
            return Err(CANCELLED_MESSAGE.to_string());
        }

        if let Some(handle) = stdout_handle {
            handle.abort();
        }
        let stderr_text = match stderr_handle.take() {
            Some(handle) => match tokio::time::timeout(STDERR_DRAIN_TIMEOUT, handle).await {
                Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).to_string(),
                _ => String::new(),
            },
            None => String::new(),
        };

        let Some(exit) = status else {
            return Err("转换失败：无法获取引擎退出状态".to_string());
        };
        if !exit.success() {
            return Err(match summarize(&stderr_text) {
                Some(text) => format!("转换失败：{text}"),
                None => format!("转换失败（退出码 {}）", exit.code().unwrap_or(-1)),
            });
        }

        if let Some(produced) = &spec.produced_output {
            if produced.exists() {
                if let Some(parent) = output.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)
                            .map_err(|error| format!("无法创建输出目录：{error}"))?;
                    }
                }
                std::fs::rename(produced, output)
                    .map_err(|error| format!("无法写入输出文件：{error}"))?;
            }
        }
        tracker.step(1.0, true);
        Ok(())
    }

    /// 内置引擎：在阻塞线程里执行，完成后取消检查。
    async fn run_in_process(
        &self,
        task: &ItemTask<'_>,
        step: &PlannedStep,
        input: &Path,
        output: &Path,
        tracker: &mut ProgressTracker<'_>,
    ) -> Result<(), String> {
        let engine_id = step.engine.clone();
        let from = step.from.clone();
        let to = step.to.clone();
        let input = input.to_path_buf();
        let output = output.to_path_buf();
        let work_dir = task.work_dir.to_path_buf();
        let quality = task.settings.image_quality;
        let managed = self.managed_binary(&engine_id);
        let result = tokio::task::spawn_blocking(move || {
            let engines = crate::modules::convert::engines::all_engines();
            let engine = engines
                .iter()
                .find(|engine| engine.id().eq_ignore_ascii_case(&engine_id))
                .ok_or_else(|| format!("未找到引擎 {engine_id}"))?;
            let request = StepRequest {
                from: &from,
                to: &to,
                input: &input,
                output: &output,
                work_dir: &work_dir,
                image_quality: quality,
                program: managed.as_deref(),
            };
            engine.run_in_process(&request)
        })
        .await
        .map_err(|error| format!("转换失败：后台任务执行出错（{error}）"))?;
        result?;
        if task.cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED_MESSAGE.to_string());
        }
        tracker.step(1.0, true);
        Ok(())
    }
}

/// 一项任务的执行上下文（全部借用，避免跨 await 的所有权转移）。
struct ItemTask<'a> {
    source: &'a Path,
    from: &'a str,
    target: &'a str,
    work_dir: &'a Path,
    settings: &'a ConvertSettings,
    cancel: &'a AtomicBool,
}

/// 入队时读取的条目快照。
struct ItemSnapshot {
    source_path: String,
    from_format: Option<String>,
    target_format: String,
}

fn is_active(status: &str) -> bool {
    status == STATUS_QUEUED || status == STATUS_RUNNING
}

fn engine_info(engine: &dyn ConvertEngine, managed: Option<&Path>) -> EngineInfo {
    let probe = engine.probe_with(managed);
    EngineInfo {
        id: engine.id().to_string(),
        display_name: engine.display_name().to_string(),
        available: probe.available,
        version: probe.version,
        reason: probe.reason,
    }
}

/// 托管二进制：已写入安装记录且文件存在时才返回。
fn resolve_managed_binary(installer: &Installer, engine_id: &str) -> Option<PathBuf> {
    let path = installer.managed_bin(engine_id)?;
    path.is_file().then_some(path)
}

/// 引擎在提示文案中的显示名。
fn engine_display_label(engine_id: &str) -> &str {
    match engine_id {
        "native" => "内置图片引擎",
        "sips" => "macOS 图像引擎",
        "ffmpeg" => "FFmpeg",
        "magick" => "ImageMagick",
        "soffice" => "LibreOffice",
        other => other,
    }
}

/// 引擎在设置中的能力描述。
fn engine_description(engine_id: &str) -> &'static str {
    match engine_id {
        "native" => "内置图片引擎，开箱即用的图片互转",
        "sips" => "macOS 内置图像引擎，PDF 与图片互转",
        "ffmpeg" => "音频、视频与动图转换",
        "magick" => "PDF 与更多图片格式",
        "soffice" => "Word / Excel / PowerPoint 转 PDF、CSV",
        _ => "",
    }
}

/// 引擎不提供应用内安装时的原因文案；可安装时返回 None。
fn unavailable_reason(engine_id: &str, available: bool, installable: bool) -> Option<String> {
    match engine_id {
        ENGINE_SIPS => Some(
            if available {
                "macOS 系统自带，无需安装"
            } else {
                "仅 macOS 可用"
            }
            .to_string(),
        ),
        // macOS 的 ImageMagick 有条目但禁用应用内安装
        "magick" if !installable && !packages_for(engine_id).is_empty() => {
            Some(MAGICK_MACOS_UNSUPPORTED.to_string())
        }
        _ => (!installable).then(|| "当前平台暂不支持应用内安装，请使用系统安装".to_string()),
    }
}

/// 是否为安装终态阶段（终态进度由服务层在重新探测后统一发送）。
fn is_terminal_install_phase(phase: &str) -> bool {
    matches!(
        phase,
        INSTALL_PHASE_DONE | INSTALL_PHASE_FAILED | INSTALL_PHASE_CANCELLED
    )
}

/// 安装结果对应的终态阶段与错误文案。
fn install_terminal_phase(
    result: &Result<(), String>,
    cancelled: bool,
) -> (&'static str, Option<String>) {
    match (result, cancelled) {
        (Ok(()), _) => (INSTALL_PHASE_DONE, None),
        (Err(_), true) => (INSTALL_PHASE_CANCELLED, None),
        (Err(message), false) => (INSTALL_PHASE_FAILED, Some(message.clone())),
    }
}

/// 安装终态进度（安装器未广播时由服务层补齐）。
fn terminal_progress(engine_id: &str, phase: &str, error: Option<String>) -> EngineInstallProgress {
    EngineInstallProgress {
        engine_id: engine_id.to_string(),
        phase: phase.to_string(),
        received_bytes: 0,
        total_bytes: 0,
        percent: None,
        bytes_per_second: None,
        eta_seconds: None,
        error,
        source: None,
        source_label: None,
        attempt: 0,
    }
}

/// 按 native / FFmpeg / ImageMagick / LibreOffice 顺序拼接引擎显示名。
///
/// macOS 图像引擎是系统自带工具，不进入「需安装」提示。
fn engine_label_list(engine_ids: &[String]) -> String {
    let mut labels: Vec<&str> = Vec::new();
    for engine_id in ["native", "ffmpeg", "magick", "soffice"] {
        if engine_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(engine_id))
        {
            labels.push(engine_display_label(engine_id));
        }
    }
    labels.join("，")
}

/// 路径中的文件名（用于原因文案）。
fn file_name_of(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// 一批源文件都无法转换到该目标格式时的原因；全部可转时返回 None。
fn target_block_reason(
    paths: &[String],
    format: &ConvertFormat,
    available: &[&str],
) -> Option<String> {
    if paths.is_empty() {
        return Some("请先添加文件".to_string());
    }
    paths
        .iter()
        .filter_map(|path| path_block_reason(path, format, available))
        .next()
}

/// 单个源文件无法转换到该目标格式时的原因；可转换时返回 None。
fn path_block_reason(path: &str, format: &ConvertFormat, available: &[&str]) -> Option<String> {
    let Some(from) = detect_format(path) else {
        return Some(format!("无法识别 {} 的格式", file_name_of(path)));
    };
    if plan_route(from.id, &format.id, available).is_some() {
        return None;
    }
    let has_engine = format.engine_ids.iter().any(|engine_id| {
        available
            .iter()
            .any(|available| available.eq_ignore_ascii_case(engine_id))
    });
    if has_engine {
        Some(format!("暂不支持 {} → {}", from.id, format.id))
    } else {
        Some(format!("需安装 {}", engine_label_list(&format.engine_ids)))
    }
}

/// 由引擎边推导每个格式的可用写出引擎（保持引擎注册顺序）。
fn formats_of(engines: &[Box<dyn ConvertEngine>]) -> Vec<ConvertFormat> {
    FORMATS
        .iter()
        .map(|def| {
            let mut engine_ids: Vec<String> = Vec::new();
            for engine in engines {
                if engine.edges().iter().any(|edge| edge.to == def.id) {
                    let id = engine.id().to_string();
                    if !engine_ids.contains(&id) {
                        engine_ids.push(id);
                    }
                }
            }
            ConvertFormat {
                id: def.id.to_string(),
                display_name: def.display_name.to_string(),
                category: def.category.to_string(),
                extensions: def.extensions.iter().map(|ext| ext.to_string()).collect(),
                writable: def.writable,
                engine_ids,
            }
        })
        .collect()
}

fn read_settings(db: &Db) -> ConvertSettings {
    let output_mode = match db.read_setting(KEY_OUTPUT_MODE).as_deref() {
        Some(OUTPUT_MODE_CUSTOM) => OUTPUT_MODE_CUSTOM,
        _ => OUTPUT_MODE_SOURCE,
    }
    .to_string();
    let output_dir = db
        .read_setting(KEY_OUTPUT_DIR)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let image_quality = db
        .read_setting(KEY_IMAGE_QUALITY)
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| (1..=100).contains(value))
        .map(|value| value as u8)
        .unwrap_or(DEFAULT_IMAGE_QUALITY);
    let download_source = db
        .read_setting(KEY_DOWNLOAD_SOURCE)
        .map(|value| DownloadPreference::from_str(&value).as_str().to_string())
        .unwrap_or_else(|| DEFAULT_DOWNLOAD_SOURCE.to_string());
    ConvertSettings {
        output_mode,
        output_dir,
        image_quality,
        download_source,
    }
}

/// 严格解析下载源（非法值返回 None，供 `update_settings` 校验）。
fn parse_download_source(value: &str) -> Option<DownloadPreference> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(DownloadPreference::Auto),
        "official" => Some(DownloadPreference::Official),
        "mirror" => Some(DownloadPreference::Mirror),
        _ => None,
    }
}

/// 为某个源文件与目标扩展名分配不冲突的输出路径。
pub fn allocate_output(
    input: &Path,
    target_ext: &str,
    settings: &ConvertSettings,
) -> Result<PathBuf, String> {
    let dir = match settings.output_mode.as_str() {
        OUTPUT_MODE_CUSTOM => {
            let dir = settings
                .output_dir
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "请先选择输出目录".to_string())?;
            let dir = PathBuf::from(dir);
            if !dir.exists() {
                std::fs::create_dir_all(&dir)
                    .map_err(|error| format!("无法创建输出目录：{error}"))?;
            }
            dir
        }
        _ => match input.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        },
    };
    let stem = input
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "源文件缺少文件名".to_string())?;
    let extension = target_ext.trim_start_matches('.').to_ascii_lowercase();
    for index in 1..=MAX_OUTPUT_ATTEMPTS {
        let name = if index == 1 {
            format!("{stem}{OUTPUT_SUFFIX}.{extension}")
        } else {
            format!("{stem}{OUTPUT_SUFFIX}-{index}.{extension}")
        };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("输出目录中同名文件过多，请清理后重试".to_string())
}

/// 按目标格式、可用引擎与路径状态构造一个待执行条目。
fn build_item(path: &str, target: &str, available: &[&str]) -> ConvertItem {
    let source = Path::new(path);
    let name = source
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    let from = detect_format(path).map(|def| def.id.to_string());
    let mut item = ConvertItem {
        id: uuid::Uuid::new_v4().to_string(),
        source_path: path.to_string(),
        source_name: name,
        from_format: from.clone(),
        status: STATUS_QUEUED.to_string(),
        progress: 0.0,
        output_path: None,
        error: None,
    };
    if !source.exists() {
        fail(&mut item, "文件不存在");
    } else if source.is_dir() {
        fail(&mut item, "暂不支持文件夹");
    } else {
        match from {
            None => fail(&mut item, "无法识别文件格式"),
            Some(from) => {
                if plan_route(&from, target, available).is_none() {
                    fail(
                        &mut item,
                        &format!("暂不支持 {from} → {target}，请安装对应引擎或更换目标格式"),
                    );
                }
            }
        }
    }
    item
}

fn fail(item: &mut ConvertItem, message: &str) {
    item.status = STATUS_FAILED.to_string();
    item.error = Some(message.to_string());
}

/// 逐项进度上报：按步骤区间换算整体进度，并按 200ms 节流。
struct ProgressTracker<'a> {
    service: &'a ConvertService,
    /// `None` 时只更新内存状态，不发事件（测试路径）
    app: Option<&'a AppHandle>,
    job_id: &'a str,
    item_id: &'a str,
    last_emit: Instant,
    last_value: f64,
    start: f64,
    span: f64,
}

impl<'a> ProgressTracker<'a> {
    fn new(
        service: &'a ConvertService,
        app: Option<&'a AppHandle>,
        job_id: &'a str,
        item_id: &'a str,
    ) -> Self {
        Self {
            service,
            app,
            job_id,
            item_id,
            last_emit: Instant::now(),
            last_value: 0.0,
            start: 0.0,
            span: 1.0,
        }
    }

    /// 设置当前步骤在整体进度中的区间。
    fn segment(&mut self, index: usize, total: usize) {
        let total = total.max(1) as f64;
        self.start = index as f64 / total;
        self.span = 1.0 / total;
    }

    /// 按步骤内比例（0..1）上报。
    fn step(&mut self, ratio: f64, force: bool) {
        let value = self.start + self.span * ratio.clamp(0.0, 1.0);
        self.emit(value, force);
    }

    fn finish(&mut self) {
        self.emit(1.0, true);
    }

    fn emit(&mut self, value: f64, force: bool) {
        let value = value.clamp(0.0, 1.0);
        if !force {
            if self.last_emit.elapsed() < PROGRESS_INTERVAL {
                return;
            }
            if (value - self.last_value).abs() < f64::EPSILON {
                return;
            }
        }
        self.last_emit = Instant::now();
        self.last_value = value;
        self.service
            .set_item_progress(self.job_id, self.item_id, value);
        if let Some(app) = self.app {
            let _ = app.emit(
                EVENT_ITEM_PROGRESS,
                ItemProgressPayload {
                    job_id: self.job_id,
                    item_id: self.item_id,
                    progress: value,
                },
            );
        }
    }
}

/// 解析 ffmpeg `-progress` 输出中的 `out_time_ms=` / `out_time_us=`（单位微秒）。
fn parse_out_time(line: &str) -> Option<f64> {
    let line = line.trim();
    let value = line
        .strip_prefix("out_time_ms=")
        .or_else(|| line.strip_prefix("out_time_us="))?;
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| *value >= 0.0)
}

/// 取 stderr 末尾若干字符作为失败摘要。
fn summarize(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let start = chars.len().saturating_sub(STDERR_TAIL_CHARS);
    let tail: String = chars[start..].iter().collect();
    let tail = tail.trim();
    if tail.is_empty() {
        None
    } else {
        Some(tail.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "convert-service-{tag}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn settings_of(mode: &str, dir: Option<&str>) -> ConvertSettings {
        ConvertSettings {
            output_mode: mode.to_string(),
            output_dir: dir.map(str::to_string),
            image_quality: 90,
            download_source: "auto".to_string(),
        }
    }

    #[test]
    fn allocate_output_uses_source_directory() {
        let dir = temp_dir("alloc-source");
        let input = dir.join("trip.png");
        std::fs::write(&input, b"x").unwrap();

        let output = allocate_output(&input, "jpg", &settings_of("source", None)).unwrap();
        assert_eq!(output, dir.join("trip_转换.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn allocate_output_increments_suffix() {
        let dir = temp_dir("alloc-suffix");
        let input = dir.join("trip.png");
        std::fs::write(&input, b"x").unwrap();
        std::fs::write(dir.join("trip_转换.jpg"), b"x").unwrap();

        let output = allocate_output(&input, "jpg", &settings_of("source", None)).unwrap();
        assert_eq!(output, dir.join("trip_转换-2.jpg"));

        std::fs::write(dir.join("trip_转换-2.jpg"), b"x").unwrap();
        let output = allocate_output(&input, "jpg", &settings_of("source", None)).unwrap();
        assert_eq!(output, dir.join("trip_转换-3.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn allocate_output_never_overwrites_existing_file() {
        let dir = temp_dir("alloc-existing");
        let input = dir.join("photo.jpeg");
        std::fs::write(&input, b"x").unwrap();
        let existing = dir.join("photo_转换.png");
        std::fs::write(&existing, b"keep").unwrap();

        let output = allocate_output(&input, ".PNG", &settings_of("source", None)).unwrap();
        assert_ne!(output, existing);
        assert_eq!(output, dir.join("photo_转换-2.png"));
        // 已有文件内容不受影响
        assert_eq!(std::fs::read(&existing).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn allocate_output_creates_custom_directory() {
        let dir = temp_dir("alloc-custom");
        let input = dir.join("photo.png");
        std::fs::write(&input, b"x").unwrap();
        let target = dir.join("输出 目录").join("子目录");

        let output = allocate_output(
            &input,
            "webp",
            &settings_of("custom", Some(target.to_string_lossy().as_ref())),
        )
        .unwrap();

        assert!(target.exists());
        assert_eq!(output, target.join("photo_转换.webp"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn allocate_output_requires_custom_directory() {
        let dir = temp_dir("alloc-missing");
        let input = dir.join("photo.png");
        std::fs::write(&input, b"x").unwrap();

        let error = allocate_output(&input, "jpg", &settings_of("custom", None)).unwrap_err();
        assert_eq!(error, "请先选择输出目录");
        let blank =
            allocate_output(&input, "jpg", &settings_of("custom", Some("   "))).unwrap_err();
        assert_eq!(blank, "请先选择输出目录");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_use_defaults_when_missing() {
        let db = Db::open_in_memory().unwrap();
        let settings = read_settings(&db);
        assert_eq!(settings.output_mode, "source");
        assert!(settings.output_dir.is_none());
        assert_eq!(settings.image_quality, 90);
    }

    #[test]
    fn settings_fall_back_on_invalid_quality() {
        let db = Db::open_in_memory().unwrap();
        for value in ["abc", "", "0", "101", "-5"] {
            db.write_setting(KEY_IMAGE_QUALITY, value).unwrap();
            assert_eq!(
                read_settings(&db).image_quality,
                90,
                "非法质量 {value:?} 应回退默认值"
            );
        }
        db.write_setting(KEY_IMAGE_QUALITY, " 55 ").unwrap();
        assert_eq!(read_settings(&db).image_quality, 55);
    }

    #[test]
    fn settings_read_custom_directory_and_mode() {
        let db = Db::open_in_memory().unwrap();
        db.write_setting(KEY_OUTPUT_MODE, "custom").unwrap();
        db.write_setting(KEY_OUTPUT_DIR, " /tmp/输出 ").unwrap();
        let settings = read_settings(&db);
        assert_eq!(settings.output_mode, "custom");
        assert_eq!(settings.output_dir.as_deref(), Some("/tmp/输出"));

        // 空目录视为未设置
        db.write_setting(KEY_OUTPUT_DIR, "   ").unwrap();
        assert!(read_settings(&db).output_dir.is_none());

        // 非法模式回退源目录
        db.write_setting(KEY_OUTPUT_MODE, "unknown").unwrap();
        assert_eq!(read_settings(&db).output_mode, "source");
    }

    #[test]
    fn settings_download_source_defaults_to_auto() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(read_settings(&db).download_source, "auto");
    }

    #[test]
    fn settings_read_three_download_sources() {
        let db = Db::open_in_memory().unwrap();
        for value in ["auto", "official", "mirror"] {
            db.write_setting(KEY_DOWNLOAD_SOURCE, value).unwrap();
            assert_eq!(read_settings(&db).download_source, value);
        }
        // 大小写与空格归一
        db.write_setting(KEY_DOWNLOAD_SOURCE, " Mirror ").unwrap();
        assert_eq!(read_settings(&db).download_source, "mirror");
    }

    #[test]
    fn settings_fall_back_on_invalid_download_source() {
        let db = Db::open_in_memory().unwrap();
        for value in ["", "ghproxy", "both", "1"] {
            db.write_setting(KEY_DOWNLOAD_SOURCE, value).unwrap();
            assert_eq!(
                read_settings(&db).download_source,
                "auto",
                "非法下载源 {value:?} 应回退 auto"
            );
        }
    }

    #[test]
    fn update_settings_persists_download_source() {
        let (service, dir) = test_service("update-download-source");
        assert_eq!(service.settings().download_source, "auto");

        let settings = service
            .update_settings(&serde_json::json!({ "downloadSource": "mirror" }))
            .unwrap();
        assert_eq!(settings.download_source, "mirror");
        assert_eq!(service.settings().download_source, "mirror");

        // 非法取值被拒绝，原值保持不变
        let error = service
            .update_settings(&serde_json::json!({ "downloadSource": "fast" }))
            .unwrap_err();
        assert!(error.contains("下载源"), "{error}");
        assert_eq!(service.settings().download_source, "mirror");

        let settings = service
            .update_settings(&serde_json::json!({ "downloadSource": "official" }))
            .unwrap();
        assert_eq!(settings.download_source, "official");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_report_engine_ids_in_registration_order() {
        let engines = crate::modules::convert::engines::all_engines();
        let formats = formats_of(&engines);

        let png = formats.iter().find(|item| item.id == "png").unwrap();
        assert_eq!(png.display_name, "PNG");
        assert_eq!(png.category, "image");
        assert!(png.writable);
        assert!(png.engine_ids.iter().any(|id| id == "native"));
        assert!(png.engine_ids.iter().any(|id| id == "ffmpeg"));

        let jpg = formats.iter().find(|item| item.id == "jpg").unwrap();
        assert!(jpg.engine_ids.iter().any(|id| id == "native"));
        assert!(jpg.extensions.iter().any(|ext| ext == "jpeg"));

        let pdf = formats.iter().find(|item| item.id == "pdf").unwrap();
        assert!(pdf.writable);
        assert!(
            pdf.engine_ids.iter().any(|id| id == "soffice"),
            "PDF 应由 LibreOffice 写出：{:?}",
            pdf.engine_ids
        );

        let docx = formats.iter().find(|item| item.id == "docx").unwrap();
        assert!(!docx.writable);
        assert_eq!(docx.category, "document");

        // 注册顺序：native 在 ffmpeg 之前
        let native = png.engine_ids.iter().position(|id| id == "native").unwrap();
        let ffmpeg = png.engine_ids.iter().position(|id| id == "ffmpeg").unwrap();
        assert!(native < ffmpeg);
    }

    #[test]
    fn build_item_marks_invalid_items_failed() {
        let dir = temp_dir("build-item");
        let source = dir.join("photo.png");
        std::fs::write(&source, b"x").unwrap();
        let available: Vec<&str> = vec!["native"];

        let queued = build_item(source.to_string_lossy().as_ref(), "jpg", &available);
        assert_eq!(queued.status, "queued");
        assert_eq!(queued.from_format.as_deref(), Some("png"));
        assert_eq!(queued.source_name, "photo.png");

        let missing = build_item(
            dir.join("missing.png").to_string_lossy().as_ref(),
            "jpg",
            &available,
        );
        assert_eq!(missing.status, "failed");
        assert_eq!(missing.error.as_deref(), Some("文件不存在"));

        let directory = build_item(dir.to_string_lossy().as_ref(), "jpg", &available);
        assert_eq!(directory.status, "failed");
        assert_eq!(directory.error.as_deref(), Some("暂不支持文件夹"));

        let unknown = dir.join("archive.zip");
        std::fs::write(&unknown, b"x").unwrap();
        let unknown = build_item(unknown.to_string_lossy().as_ref(), "jpg", &available);
        assert_eq!(unknown.status, "failed");
        assert_eq!(unknown.error.as_deref(), Some("无法识别文件格式"));

        // 缺少文档引擎时 docx → pdf 无路线
        let document = dir.join("report.docx");
        std::fs::write(&document, b"x").unwrap();
        let document = build_item(document.to_string_lossy().as_ref(), "pdf", &available);
        assert_eq!(document.status, "failed");
        assert_eq!(
            document.error.as_deref(),
            Some("暂不支持 docx → pdf，请安装对应引擎或更换目标格式")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_out_time_reads_microseconds() {
        assert_eq!(parse_out_time("out_time_ms=1500000\n"), Some(1_500_000.0));
        assert_eq!(parse_out_time("out_time_us=250000"), Some(250_000.0));
        assert_eq!(parse_out_time("progress=continue"), None);
        assert_eq!(parse_out_time("out_time_ms=abc"), None);
        assert_eq!(parse_out_time("out_time_ms=-1"), None);
    }

    #[test]
    fn summarize_keeps_tail_only() {
        assert!(summarize("   ").is_none());
        let long = "错".repeat(600);
        let tail = summarize(&long).unwrap();
        assert_eq!(tail.chars().count(), STDERR_TAIL_CHARS);
        assert_eq!(summarize("失败原因").as_deref(), Some("失败原因"));
    }

    // ---------------- 队列端到端 ----------------

    /// 构造一个真实服务（内存库 + 临时数据目录），不带 AppHandle。
    fn test_service(tag: &str) -> (ConvertService, PathBuf) {
        let dir = temp_dir(tag);
        let db = Arc::new(Db::open_in_memory().unwrap());
        let service = ConvertService::new(db, dir.clone());
        (service, dir)
    }

    /// 在指定目录写一张 8×8 PNG。
    fn write_png(path: &Path) {
        let image = image::RgbImage::from_fn(8, 8, |x, y| {
            image::Rgb([(x * 30) as u8, (y * 30) as u8, 128])
        });
        image.save(path).unwrap();
    }

    #[test]
    fn queue_converts_png_to_jpg_end_to_end() {
        tauri::async_runtime::block_on(async {
            let (service, dir) = test_service("queue-png-jpg");
            let source = dir.join("out.png");
            write_png(&source);

            let job = service
                .enqueue_for_test(vec![source.to_string_lossy().to_string()], "jpg")
                .unwrap();
            let job_id = job.id.clone();
            assert_eq!(job.items.len(), 1);
            assert_eq!(job.items[0].status, "queued");

            service.drain_queue_for_test().await;

            let state = service.state();
            let job = state
                .jobs
                .iter()
                .find(|job| job.id == job_id)
                .expect("任务应保留在状态中");
            assert_eq!(job.target_format, "jpg");
            let item = &job.items[0];
            assert_eq!(item.status, "done", "错误信息：{:?}", item.error);
            assert_eq!(item.progress, 1.0);

            let output = item.output_path.clone().expect("缺少输出路径");
            assert!(
                output.ends_with("_转换.jpg"),
                "输出命名不符合约定：{output}"
            );
            let output_path = PathBuf::from(&output);
            assert!(output_path.exists());
            let decoded = image::open(&output_path).expect("输出文件应可解码");
            assert_eq!((decoded.width(), decoded.height()), (8, 8));

            // 工作目录已清理
            let work_dir = service.tmp_root().join(&job.id).join(&item.id);
            assert!(!work_dir.exists(), "工作目录未清理：{}", work_dir.display());

            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn queue_keeps_failed_item_for_missing_file() {
        tauri::async_runtime::block_on(async {
            let (service, dir) = test_service("queue-missing");
            let missing = dir.join("不存在.png");

            let job = service
                .enqueue_for_test(vec![missing.to_string_lossy().to_string()], "jpg")
                .unwrap();
            let job_id = job.id.clone();
            assert_eq!(job.items[0].status, "failed");
            assert_eq!(job.items[0].error.as_deref(), Some("文件不存在"));

            // 全部条目已失败，drain 不会执行任何项，状态保持不变
            service.drain_queue_for_test().await;

            let state = service.state();
            let job = state.jobs.iter().find(|job| job.id == job_id).unwrap();
            let item = &job.items[0];
            assert_eq!(item.status, "failed");
            assert!(item.output_path.is_none());
            assert_eq!(item.error.as_deref(), Some("文件不存在"));
            assert!(!service.worker_running.load(Ordering::SeqCst));

            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    // ---------------- 引擎托管与卸载保护 ----------------

    /// 写一个可执行的 shell 脚本（托管引擎替身）。
    #[cfg(unix)]
    fn write_script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn managed_binary_is_detected_and_probed_first() {
        let dir = temp_dir("managed-probe");
        let managed_dir = dir.join("engines").join("ffmpeg");
        let bin = managed_dir.join("ffmpeg");
        write_script(&bin, "#!/bin/sh\necho 'ffmpeg version 9.9.9-managed'\n");
        std::fs::write(
            managed_dir.join("engine.json"),
            r#"{"version":"b6.1.1","bin":"ffmpeg","source":"managed","installedAt":1}"#,
        )
        .unwrap();

        let db = Arc::new(Db::open_in_memory().unwrap());
        let service = ConvertService::new(db, dir.clone());
        assert_eq!(service.managed_binary("ffmpeg"), Some(bin));
        assert!(service.managed_binary("native").is_none());

        let ffmpeg = service
            .state()
            .engines
            .into_iter()
            .find(|info| info.id == "ffmpeg")
            .unwrap();
        assert!(ffmpeg.available);
        assert_eq!(
            ffmpeg.version.as_deref(),
            Some("ffmpeg version 9.9.9-managed")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_can_uninstall_blocks_native_and_running_engine() {
        let (service, dir) = test_service("uninstall-guard");
        assert_eq!(
            service.ensure_can_uninstall("native").unwrap_err(),
            "内置引擎无需卸载"
        );
        assert!(service.ensure_can_uninstall("ffmpeg").is_ok());

        service.set_active_engine_for_test(Some("ffmpeg"));
        assert_eq!(
            service.ensure_can_uninstall("ffmpeg").unwrap_err(),
            "有转换任务正在使用该引擎，请稍后再试"
        );
        assert!(service.ensure_can_uninstall("magick").is_ok());

        service.set_active_engine_for_test(None);
        assert!(service.ensure_can_uninstall("ffmpeg").is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------------- 目标兼容性检查 ----------------

    #[test]
    fn check_targets_lists_writable_formats_in_order() {
        let (service, dir) = test_service("check-order");
        let checks = service.check_targets(&[]);
        let expected: Vec<&str> = FORMATS
            .iter()
            .filter(|def| def.writable)
            .map(|def| def.id)
            .collect();
        assert_eq!(
            checks
                .iter()
                .map(|check| check.format_id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(checks.iter().all(|check| !check.supported));
        assert!(checks
            .iter()
            .all(|check| check.reason.as_deref() == Some("请先添加文件")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_targets_reports_mixed_sources() {
        let (service, dir) = test_service("check-mixed");
        let png = dir.join("photo.png");
        write_png(&png);
        let docx = dir.join("报告.docx");
        let png_path = png.to_string_lossy().to_string();
        let docx_path = docx.to_string_lossy().to_string();

        // 单个 PNG：JPG 目标可用
        let single = service.check_targets(std::slice::from_ref(&png_path));
        let jpg = single
            .iter()
            .find(|check| check.format_id == "jpg")
            .unwrap();
        assert!(jpg.supported, "png → jpg 应可用：{:?}", jpg.reason);
        assert!(jpg.reason.is_none());

        // PNG + DOCX：PDF 目标不可用（缺 LibreOffice 或路线不支持）
        let mixed = service.check_targets(&[png_path, docx_path]);
        let pdf = mixed.iter().find(|check| check.format_id == "pdf").unwrap();
        assert!(!pdf.supported);
        let reason = pdf.reason.clone().unwrap_or_default();
        assert!(
            reason.contains("LibreOffice") || reason.contains("暂不支持"),
            "原因不符合预期：{reason}"
        );

        // 未知扩展名
        let unknown =
            service.check_targets(&[dir.join("archive.zip").to_string_lossy().to_string()]);
        assert!(unknown.iter().all(|check| !check.supported));
        assert!(unknown.iter().all(|check| check
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("无法识别")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------------- 引擎目录与安装状态机 ----------------

    #[test]
    fn engine_catalog_reports_sources_and_packages() {
        let (service, dir) = test_service("catalog");
        let catalog = service.engine_catalog();
        assert_eq!(
            catalog
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            vec!["native", "sips", "ffmpeg", "magick", "soffice"]
        );

        let native = &catalog[0];
        assert_eq!(native.display_name, "内置图片引擎");
        assert_eq!(native.description, "内置图片引擎，开箱即用的图片互转");
        assert!(native.available);
        assert_eq!(native.version.as_deref(), Some("built-in"));
        assert_eq!(native.source, "builtin");
        assert!(!native.installable);
        assert_eq!(
            native.unsupported_reason.as_deref(),
            Some("内置引擎，无需安装")
        );
        assert!(native.package_version.is_none());
        assert!(!native.installing);

        let sips = catalog.iter().find(|entry| entry.id == "sips").unwrap();
        assert_eq!(sips.display_name, "macOS 图像引擎");
        assert_eq!(sips.description, "macOS 内置图像引擎，PDF 与图片互转");
        assert!(!sips.installable);
        assert!(sips.package_version.is_none());
        assert!(sips.source_url.is_none());
        assert!(!sips.installing);
        #[cfg(target_os = "macos")]
        {
            // 本机 macOS 自带 sips：可用且来源为 system
            assert!(sips.available, "探测失败：{:?}", sips.version);
            assert_eq!(sips.source, "system");
            assert_eq!(
                sips.unsupported_reason.as_deref(),
                Some("macOS 系统自带，无需安装")
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert!(!sips.available);
            assert_eq!(sips.source, "missing");
            assert_eq!(sips.unsupported_reason.as_deref(), Some("仅 macOS 可用"));
        }

        let magick = catalog.iter().find(|entry| entry.id == "magick").unwrap();
        #[cfg(target_os = "macos")]
        {
            // macOS 便携包依赖 libomp：不可应用内安装，但保留官方页面
            assert!(!magick.installable);
            assert!(magick.package_version.is_none());
            let reason = magick.unsupported_reason.clone().unwrap_or_default();
            assert!(reason.contains("libomp"), "原因不符合预期：{reason}");
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert!(magick.installable);
            assert!(magick.unsupported_reason.is_none());
        }

        let ffmpeg = catalog.iter().find(|entry| entry.id == "ffmpeg").unwrap();
        assert!(ffmpeg.installable);
        assert_eq!(ffmpeg.package_version.as_deref(), Some("b6.1.1"));
        assert_eq!(ffmpeg.license.as_deref(), Some("GPLv3"));
        assert!(ffmpeg.package_size.unwrap_or_default() > 0);
        assert!(ffmpeg.platform.is_some());
        assert!(ffmpeg.unsupported_reason.is_none());
        assert!(ffmpeg
            .source_url
            .as_deref()
            .unwrap_or_default()
            .starts_with("https://"));
        // 未托管时按系统是否安装区分来源：CI 等测试机可能未预装 FFmpeg
        assert_eq!(
            ffmpeg.source,
            if ffmpeg.available {
                "system"
            } else {
                "missing"
            }
        );
        assert!(ffmpeg.managed_version.is_none());
        assert!(!ffmpeg.installing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_guard_enforces_single_install() {
        let (service, dir) = test_service("install-guard");
        assert!(service.install_guard("ffmpeg").is_ok());
        assert_eq!(
            service.install_guard("native").unwrap_err(),
            "内置引擎无需安装"
        );

        *service.install_lock.lock() = Some("magick".to_string());
        assert_eq!(
            service.install_guard("ffmpeg").unwrap_err(),
            "正在安装其它引擎，请稍后再试"
        );
        let magick_err = service.install_guard("magick").unwrap_err();
        if cfg!(target_os = "macos") {
            // macOS 上 ImageMagick 已禁用应用内安装，平台检查先于安装锁
            assert_eq!(magick_err, "当前平台暂不支持安装该引擎，请使用系统安装");
        } else {
            assert_eq!(magick_err, "该引擎正在安装");
        }
        *service.install_lock.lock() = None;

        service
            .installing
            .lock()
            .insert("ffmpeg".to_string(), Arc::new(AtomicBool::new(false)));
        assert_eq!(
            service.install_guard("ffmpeg").unwrap_err(),
            "该引擎正在安装"
        );
        service.installing.lock().remove("ffmpeg");
        // 无冲突且平台有安装包时放行
        assert!(service.install_guard("ffmpeg").is_ok());
        if cfg!(target_os = "macos") {
            assert!(service.install_guard("magick").is_err());
        } else {
            assert!(service.install_guard("magick").is_ok());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_engine_install_toggles_token() {
        let (service, dir) = test_service("install-cancel");
        assert_eq!(
            service.cancel_engine_install("ffmpeg").unwrap_err(),
            "该引擎当前没有进行中的安装"
        );

        let cancel = Arc::new(AtomicBool::new(false));
        service
            .installing
            .lock()
            .insert("ffmpeg".to_string(), Arc::clone(&cancel));
        assert!(service.cancel_engine_install("ffmpeg").is_ok());
        assert!(cancel.load(Ordering::SeqCst));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstall_engine_rejects_native_running_and_installing() {
        let (service, dir) = test_service("uninstall-engine");
        assert_eq!(
            service.uninstall_engine("native").unwrap_err(),
            "内置引擎无需卸载"
        );

        service.set_active_engine_for_test(Some("ffmpeg"));
        assert_eq!(
            service.uninstall_engine("ffmpeg").unwrap_err(),
            "有转换任务正在使用该引擎，请稍后再试"
        );
        service.set_active_engine_for_test(None);

        service
            .installing
            .lock()
            .insert("ffmpeg".to_string(), Arc::new(AtomicBool::new(false)));
        assert_eq!(
            service.uninstall_engine("ffmpeg").unwrap_err(),
            "该引擎正在安装，请稍后再试"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------------- 安装终态时序 ----------------

    #[test]
    fn install_progress_forwards_only_non_terminal_phases() {
        for phase in ["downloading", "verifying", "extracting", "installing"] {
            assert!(!is_terminal_install_phase(phase), "{phase} 应转发给前端");
        }
        for phase in ["done", "failed", "cancelled"] {
            assert!(
                is_terminal_install_phase(phase),
                "{phase} 应由收尾阶段统一发送"
            );
        }
    }

    #[test]
    fn install_terminal_phase_follows_result_and_cancel() {
        assert_eq!(install_terminal_phase(&Ok(()), false).0, "done");
        // 安装成功但取消令牌被置位仍算完成
        assert_eq!(install_terminal_phase(&Ok(()), true).0, "done");

        let (phase, error) = install_terminal_phase(&Err("下载失败".to_string()), true);
        assert_eq!(phase, "cancelled");
        assert!(error.is_none());

        let (phase, error) = install_terminal_phase(&Err("下载失败".to_string()), false);
        assert_eq!(phase, "failed");
        assert_eq!(error.as_deref(), Some("下载失败"));
    }

    #[test]
    fn release_install_clears_installing_and_lock() {
        let (service, dir) = test_service("release-install");
        service
            .installing
            .lock()
            .insert("ffmpeg".to_string(), Arc::new(AtomicBool::new(false)));
        *service.install_lock.lock() = Some("ffmpeg".to_string());

        service.release_install("ffmpeg");
        assert!(!service.is_engine_installing("ffmpeg"));
        assert!(service.install_lock.lock().is_none());

        // 锁属于其它引擎时不误清
        *service.install_lock.lock() = Some("soffice".to_string());
        service.release_install("ffmpeg");
        assert_eq!(service.install_lock.lock().as_deref(), Some("soffice"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_engine_available_reads_probe_cache() {
        let (service, dir) = test_service("engine-available");
        assert!(service.is_engine_available("native"));
        assert!(!service.is_engine_available("unknown-engine"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
