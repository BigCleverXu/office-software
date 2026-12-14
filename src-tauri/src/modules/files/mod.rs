//! 文件搜索模块：内存索引 + 增量监听 + 预览 / 打开 / 定位。
//!
//! 索引保存在内存中，SQLite 只保存搜索目录与设置；快照写入
//! `app_data_dir/files-index/index.bin`，启动时优先加载。

mod disks;
mod index;
mod search;
mod snapshot;

pub mod providers {
    #[cfg(windows)]
    pub mod ntfs;
    pub mod walk;
    pub mod watch;
}

#[cfg(windows)]
mod win_svc;

use crate::db::Db;
use crate::modules::settings::{open_with_default, reveal_in_file_manager};
use crate::state::AppState;
use index::{mtime_seconds, FilesIndex, IndexSnapshot};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use snapshot::SnapshotStore;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

pub use index::extension_of as file_extension_of;
pub use index::kind_index_of;

pub const MAX_RESULTS: i64 = 200;
pub const MAX_TEXT_PREVIEW_BYTES: u64 = 204800;
/// 文档内嵌预览体积上限（50 MB），超过后返回 unsupported
pub const MAX_DOCUMENT_PREVIEW_BYTES: u64 = 52_428_800;
pub const BINARY_SNIFF_BYTES: u64 = 8192;
/// 快照超过该时长后在后台重建一次（24 小时）
pub const REINDEX_INTERVAL_MS: i64 = 86_400_000;
/// 软阈值：条目数超过后给出非阻断提示，但不再截断索引
pub const INDEX_WARNING_ENTRIES: usize = 10_000_000;
/// 软阈值：估算内存超过后给出非阻断提示（约 1.5 GB）
pub const INDEX_MEMORY_WARNING_BYTES: u64 = 1_500_000_000;
/// 快照保存最小间隔（2 分钟）；索引未变化时不保存
const SAVE_THROTTLE_MS: i64 = 120_000;
const SERVICE_DECLINED_KEY: &str = "files_service_install_declined";

pub const FILE_KINDS: [&str; 8] = [
    "folder", "image", "document", "video", "audio", "archive", "code", "other",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub dir: String,
    pub extension: String,
    pub kind: String,
    pub size: i64,
    pub modified_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileCounts {
    pub folder: i64,
    pub image: i64,
    pub document: i64,
    pub video: i64,
    pub audio: i64,
    pub archive: i64,
    pub code: i64,
    pub other: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchResult {
    pub entries: Vec<FileEntry>,
    pub total: i64,
    pub took_ms: i64,
    pub counts: FileCounts,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchState {
    pub roots: Vec<String>,
    pub indexed_count: i64,
    pub indexed_at: Option<i64>,
    pub scanning: bool,
    pub scan_scanned: i64,
    /// 本次扫描预计总数；0 表示仍在统计
    pub scan_total: i64,
    /// 'counting' 或 'indexing'
    pub scan_phase: String,
    pub scan_current_dir: String,
    /// 当前索引引擎：'ntfs' 或 'walker'
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// 服务不可用 / 安装失败的原因
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_error: Option<String>,
    /// 扫描异常（磁盘不可读等）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scan_error: Option<String>,
    /// 索引规模软阈值提示（非阻断，不截断索引）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_warning: Option<String>,
    /// 用户是否拒绝过 UAC 提权
    pub service_declined: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileScanProgress {
    pub scanned: i64,
    /// 预计总数；0 表示仍在统计
    pub total: i64,
    /// 'counting' 或 'indexing'
    pub phase: String,
    pub current_dir: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePreviewResult {
    pub ok: bool,
    pub entry: Option<FileEntry>,
    pub preview: Option<Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileActionResult {
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchQuery {
    #[serde(default)]
    pub keyword: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
}

/// 按扩展名判定类型（对外契约使用字符串）。
pub fn file_kind_of(name: &str) -> &'static str {
    FILE_KINDS[kind_index_of(name) as usize]
}

pub fn to_app_file_url(path: &str) -> String {
    let encoded =
        percent_encoding::utf8_percent_encode(path, percent_encoding::NON_ALPHANUMERIC).to_string();
    #[cfg(target_os = "windows")]
    {
        format!("http://app-file.localhost/{encoded}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("app-file://localhost/{encoded}")
    }
}

fn content_type_of(path: &str) -> &'static str {
    let extension = file_extension_of(path);
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "opus" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xls" => "application/vnd.ms-excel",
        "csv" => "text/csv; charset=utf-8",
        "txt" | "md" | "log" | "ini" | "conf" | "env" | "htm" | "html" | "xml" | "json" | "yml"
        | "yaml" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// 文档内嵌预览类型：pdf / docx / sheet，其余返回 None。
fn document_preview_kind(extension: &str) -> Option<&'static str> {
    match extension.to_ascii_lowercase().as_str() {
        "pdf" => Some("pdf"),
        "docx" => Some("docx"),
        "xlsx" | "xls" => Some("sheet"),
        _ => None,
    }
}

/// 文档预览响应；类型不支持或体积超限时按 unsupported 返回。
fn document_preview(extension: &str, size: i64, url: &str) -> Option<Value> {
    let kind = document_preview_kind(extension)?;
    if size.max(0) as u64 > MAX_DOCUMENT_PREVIEW_BYTES {
        return Some(json!({ "type": "unsupported", "reason": "文件过大，暂不支持内嵌预览" }));
    }
    Some(json!({ "type": kind, "url": url }))
}

fn entry_of(path: &Path, metadata: &std::fs::Metadata) -> FileEntry {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let is_dir = metadata.is_dir();
    FileEntry {
        path: path.to_string_lossy().to_string(),
        name: name.clone(),
        dir: path
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default(),
        extension: if is_dir {
            String::new()
        } else {
            file_extension_of(&name)
        },
        kind: if is_dir {
            "folder".to_string()
        } else {
            file_kind_of(&name).to_string()
        },
        size: if is_dir { 0 } else { metadata.len() as i64 },
        modified_at: mtime_seconds(metadata.modified().ok()) as i64 * 1000,
    }
}

fn is_inside(root: &Path, target: &Path) -> bool {
    target == root
        || target
            .strip_prefix(root)
            .map(|rest| !rest.as_os_str().is_empty())
            .unwrap_or(false)
}

/// 扫描错误只保留真实失败；不再有「文件过多」截断文案。
fn scan_error_of(errors: &[String]) -> Option<String> {
    if errors.is_empty() {
        None
    } else {
        Some(errors.join("；"))
    }
}

/// 估算索引内存占用（字节）：条目约 32 字节、子节点表约 4 字节/条，加上名字池。
fn estimate_index_bytes(index: &FilesIndex) -> u64 {
    index.entries.len() as u64 * 36 + index.names.len() as u64
}

/// 按软阈值生成非阻断提示；未超阈值返回 None。
fn index_warning_of(indexed_count: usize, memory_bytes: u64) -> Option<String> {
    if indexed_count <= INDEX_WARNING_ENTRIES && memory_bytes <= INDEX_MEMORY_WARNING_BYTES {
        return None;
    }
    Some(format!(
        "当前索引 {} 条，估算占用内存约 {:.1} GB。如设备内存有限，可排除部分磁盘后重建索引；搜索仍可正常使用。",
        indexed_count,
        memory_bytes as f64 / 1_073_741_824.0
    ))
}

/// 生成待保存快照：walker 模式就地压实墓碑；NTFS 模式条目 id 与 FRN 映射绑定，
/// 改为生成不含墓碑的副本快照，避免破坏增量监听。
fn snapshot_for_save(
    index: &mut FilesIndex,
    saved_at: i64,
    compact_in_place: bool,
) -> IndexSnapshot {
    index.saved_at = Some(saved_at);
    // 无墓碑时跳过一次全量 compact，避免全盘扫描后白白重建 500 万条索引。
    if compact_in_place && index.deleted > 0 {
        index.compact();
    }
    index.to_compacted_snapshot(saved_at)
}

/// 保存成功时按代际决定是否清除脏标记：保存期间有新变更则保持脏。
fn clear_dirty_if_unchanged(dirty: &AtomicBool, generation: &AtomicU64, captured: u64) -> bool {
    if generation.load(Ordering::SeqCst) == captured {
        dirty.store(false, Ordering::SeqCst);
        true
    } else {
        false
    }
}

/// 后台保存结束（含 panic）时释放单飞标记。
struct SavingGuard(Arc<AtomicBool>);

impl Drop for SavingGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// 安装后给服务启动留出短暂等待，避免刚装完就判定不可用。
#[cfg(windows)]
fn wait_service() -> bool {
    for _ in 0..10 {
        if providers::ntfs::available() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    false
}

struct FileRuntime {
    engine: String,
    service_error: Option<String>,
    scan_error: Option<String>,
}

impl Default for FileRuntime {
    fn default() -> Self {
        Self {
            engine: "walker".to_string(),
            service_error: None,
            scan_error: None,
        }
    }
}

pub struct FileService {
    pub db: Arc<Db>,
    index: Arc<RwLock<FilesIndex>>,
    store: Arc<SnapshotStore>,
    roots: Arc<RwLock<Vec<String>>>,
    runtime: Arc<Mutex<FileRuntime>>,
    scanning: Arc<AtomicBool>,
    scan_scanned: Arc<AtomicI64>,
    scan_total: Arc<AtomicI64>,
    scan_phase: Arc<Mutex<String>>,
    scan_current_dir: Arc<Mutex<String>>,
    watcher: Mutex<Option<providers::watch::WatchGuard>>,
    last_save: Arc<Mutex<i64>>,
    /// 索引是否自上次保存后发生变化
    dirty: Arc<AtomicBool>,
    /// 索引变更代际：用于判断保存期间是否又有新变更
    generation: Arc<AtomicU64>,
    /// 快照保存单飞标记
    saving: Arc<AtomicBool>,
    /// 串行化快照写盘，避免全量扫描的立即保存与后台保存同时写同一文件
    save_lock: Arc<Mutex<()>>,
    #[cfg(windows)]
    ntfs: Mutex<Option<providers::ntfs::NtfsState>>,
    #[cfg(windows)]
    ntfs_generation: Arc<AtomicU64>,
}

impl FileService {
    pub fn new(db: Arc<Db>, data_dir: &Path) -> Self {
        Self {
            db,
            index: Arc::new(RwLock::new(FilesIndex::new())),
            store: Arc::new(SnapshotStore::new(data_dir.join("files-index"))),
            roots: Arc::new(RwLock::new(Vec::new())),
            runtime: Arc::new(Mutex::new(FileRuntime::default())),
            scanning: Arc::new(AtomicBool::new(false)),
            scan_scanned: Arc::new(AtomicI64::new(0)),
            scan_total: Arc::new(AtomicI64::new(0)),
            scan_phase: Arc::new(Mutex::new(String::new())),
            scan_current_dir: Arc::new(Mutex::new(String::new())),
            watcher: Mutex::new(None),
            last_save: Arc::new(Mutex::new(0)),
            dirty: Arc::new(AtomicBool::new(false)),
            generation: Arc::new(AtomicU64::new(0)),
            saving: Arc::new(AtomicBool::new(false)),
            save_lock: Arc::new(Mutex::new(())),
            #[cfg(windows)]
            ntfs: Mutex::new(None),
            #[cfg(windows)]
            ntfs_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    // ---------------- 索引范围与服务状态 ----------------

    /// 当前索引范围：自动枚举的本机本地磁盘（缓存为空时实时枚举）。
    pub fn get_roots(&self) -> Vec<String> {
        let cached = self.roots.read().clone();
        if cached.is_empty() {
            disks::local_disks()
        } else {
            cached
        }
    }

    fn refresh_scope(&self) -> Vec<String> {
        let disks = disks::local_disks();
        *self.roots.write() = disks.clone();
        disks
    }

    fn declined(&self) -> bool {
        matches!(
            self.db.read_setting(SERVICE_DECLINED_KEY).as_deref(),
            Some("1") | Some("true")
        )
    }

    fn set_declined(&self, value: bool) {
        let _ = self
            .db
            .write_setting(SERVICE_DECLINED_KEY, if value { "1" } else { "0" });
    }

    /// 用户点击「重试安装」时清除拒绝标记。
    pub fn clear_declined(&self) {
        self.set_declined(false);
    }

    // ---------------- 状态 ----------------

    pub fn state(&self) -> FileSearchState {
        let index = self.index.read();
        let runtime = self.runtime.lock();
        let indexed_count = index.len();
        FileSearchState {
            roots: self.get_roots(),
            indexed_count: indexed_count as i64,
            indexed_at: index.saved_at,
            scanning: self.scanning.load(Ordering::SeqCst),
            scan_scanned: self.scan_scanned.load(Ordering::SeqCst),
            scan_total: self.scan_total.load(Ordering::SeqCst),
            scan_phase: self.scan_phase.lock().clone(),
            scan_current_dir: self.scan_current_dir.lock().clone(),
            engine: Some(runtime.engine.clone()),
            service_error: runtime.service_error.clone(),
            scan_error: runtime.scan_error.clone(),
            index_warning: index_warning_of(indexed_count, estimate_index_bytes(&index)),
            service_declined: self.declined(),
        }
    }

    fn emit_state(&self, app: &AppHandle) {
        let _ = app.emit("files:state-changed", self.state());
    }

    // ---------------- 建索引 ----------------

    /// 启动流水线：后台加载快照 → 确保索引服务 → 全盘扫描，主线程立即返回。
    pub fn startup(self: &Arc<Self>, app: AppHandle) {
        let this = self.clone();
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let roots = this.refresh_scope();
            if roots.is_empty() {
                this.runtime.lock().scan_error = Some("未检测到可索引的本地磁盘".to_string());
                this.emit_state(&app);
                return;
            }
            let load_started = std::time::Instant::now();
            let mut loaded = false;
            if let Some(loaded_index) = this.store.load() {
                // 空快照（历史异常写入）视为无效，强制重新扫描
                if loaded_index.same_roots(&roots) && (!loaded_index.is_empty() || roots.is_empty())
                {
                    *this.index.write() = loaded_index;
                    loaded = true;
                }
            }
            eprintln!("[files] 快照加载耗时 {:?}", load_started.elapsed());
            this.emit_state(&app);
            // 让窗口先完成首帧，再启动服务检查与全盘扫描。
            std::thread::sleep(std::time::Duration::from_millis(800));
            this.ensure_service(&app);
            let base_stale = !loaded
                || crate::models::now_ms() - this.index.read().saved_at.unwrap_or(0)
                    > REINDEX_INTERVAL_MS;
            #[cfg(windows)]
            let stale = {
                let mut stale = base_stale;
                if this.runtime.lock().engine == "ntfs" && this.ntfs.lock().is_none() {
                    stale = true;
                }
                stale
            };
            #[cfg(not(windows))]
            let stale = base_stale;
            if stale {
                this.rescan(app.clone());
            } else {
                this.start_watch(app.clone());
            }
            eprintln!("[files] 启动流水线耗时 {:?}", started.elapsed());
        });
    }

    /// 当前索引引擎（供状态命令快速读取，不触发管道 ping）。
    pub fn engine(&self) -> String {
        self.runtime.lock().engine.clone()
    }

    /// Windows：确保索引服务可用（必要时自动提权安装一次）。
    #[cfg(windows)]
    fn ensure_service(self: &Arc<Self>, app: &AppHandle) {
        if providers::ntfs::available() {
            let mut runtime = self.runtime.lock();
            runtime.engine = "ntfs".to_string();
            runtime.service_error = None;
            drop(runtime);
            self.emit_state(app);
            return;
        }
        {
            let mut runtime = self.runtime.lock();
            runtime.engine = "walker".to_string();
            runtime.service_error = None;
        }
        if self.declined() {
            self.runtime.lock().service_error =
                Some("未启用 NTFS 加速（已跳过管理员授权），当前为普通模式".to_string());
            self.emit_state(app);
            return;
        }
        if win_svc::service_binary().is_none() {
            self.runtime.lock().service_error =
                Some("未找到索引服务程序，当前为普通模式".to_string());
            self.emit_state(app);
            return;
        }
        match win_svc::run_elevated("--install") {
            Ok(()) => {
                let available = wait_service();
                let mut runtime = self.runtime.lock();
                runtime.engine = if available { "ntfs" } else { "walker" }.to_string();
                runtime.service_error = if available {
                    None
                } else {
                    Some("索引服务已安装但未运行，当前为普通模式".to_string())
                };
            }
            Err(error) => {
                self.set_declined(true);
                let mut runtime = self.runtime.lock();
                runtime.engine = "walker".to_string();
                runtime.service_error = Some(format!("未启用 NTFS 加速：{error}"));
            }
        }
        self.emit_state(app);
    }

    /// 非 Windows：直接使用普通遍历。
    #[cfg(not(windows))]
    fn ensure_service(self: &Arc<Self>, app: &AppHandle) {
        let mut runtime = self.runtime.lock();
        runtime.engine = "walker".to_string();
        runtime.service_error = None;
        drop(runtime);
        self.emit_state(app);
    }

    /// 手动重试安装服务：清除拒绝标记后重新提权安装，并立即重建索引。
    pub fn install_service(self: &Arc<Self>, app: &AppHandle) -> FileActionResult {
        self.clear_declined();
        #[cfg(windows)]
        {
            if win_svc::service_binary().is_none() {
                let message = "未找到索引服务程序".to_string();
                self.runtime.lock().service_error = Some(message.clone());
                return FileActionResult {
                    ok: false,
                    error: Some(message),
                };
            }
            match win_svc::run_elevated("--install") {
                Ok(()) => {
                    let available = wait_service();
                    {
                        let mut runtime = self.runtime.lock();
                        runtime.engine = if available { "ntfs" } else { "walker" }.to_string();
                        runtime.service_error = if available {
                            None
                        } else {
                            Some("索引服务已安装但未运行".to_string())
                        };
                    }
                    self.rescan(app.clone());
                    FileActionResult {
                        ok: available,
                        error: if available {
                            None
                        } else {
                            Some("索引服务已安装但未运行".to_string())
                        },
                    }
                }
                Err(error) => {
                    self.set_declined(true);
                    self.runtime.lock().service_error = Some(format!("未启用 NTFS 加速：{error}"));
                    self.emit_state(app);
                    FileActionResult {
                        ok: false,
                        error: Some(error),
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = app;
            FileActionResult {
                ok: false,
                error: Some("索引服务仅支持 Windows".to_string()),
            }
        }
    }

    /// 全量重建当前搜索目录的索引（后台线程）。
    pub fn rescan(self: &Arc<Self>, app: AppHandle) {
        if self.scanning.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.watcher.lock() = None;
        #[cfg(windows)]
        {
            self.ntfs_generation.fetch_add(1, Ordering::SeqCst);
            *self.ntfs.lock() = None;
        }
        self.scan_scanned.store(0, Ordering::SeqCst);
        self.scan_total.store(0, Ordering::SeqCst);
        self.scan_phase.lock().clear();
        self.scan_current_dir.lock().clear();
        self.runtime.lock().scan_error = None;
        self.emit_state(&app);
        let fresh = self.index.read().is_empty();
        let this = self.clone();
        std::thread::spawn(move || {
            let roots = this.refresh_scope();
            if roots.is_empty() {
                this.runtime.lock().scan_error = Some("未检测到可索引的本地磁盘".to_string());
                this.finish_scan(&app, 0);
                return;
            }
            #[cfg(windows)]
            let ntfs_ready = providers::ntfs::available();
            #[cfg(not(windows))]
            let ntfs_ready = false;
            // 首次索引且无 NTFS 服务：边扫边写活动索引，扫描期间即可搜索。
            if fresh && !ntfs_ready {
                this.scan_fresh(&app, &roots);
                return;
            }
            let mut next = FilesIndex::new();
            next.set_roots(&roots);
            let mut total = 0i64;
            #[cfg(windows)]
            let mut used_ntfs = false;
            #[cfg(not(windows))]
            let used_ntfs = false;
            let mut errors: Vec<String> = Vec::new();
            #[cfg(windows)]
            {
                if ntfs_ready {
                    let mut progress = |scanned: i64, count: i64, dir: &Path| {
                        let phase = if count > 0 { "indexing" } else { "counting" };
                        this.emit_progress(&app, scanned, count, phase, dir);
                    };
                    match providers::ntfs::scan(&mut next, &roots, usize::MAX, &mut progress) {
                        Ok((state, count)) => {
                            if next.is_empty() {
                                errors.push("NTFS 索引结果为空，已回退普通遍历".to_string());
                                next = FilesIndex::new();
                                next.set_roots(&roots);
                            } else {
                                *this.ntfs.lock() = Some(state);
                                this.runtime.lock().engine = "ntfs".to_string();
                                used_ntfs = true;
                                total = next.len() as i64;
                                this.scan_total.store(count as i64, Ordering::SeqCst);
                            }
                        }
                        Err(error) => {
                            eprintln!("[files] NTFS 索引失败，回退用户态遍历: {error}");
                            errors.push(error);
                            next = FilesIndex::new();
                            next.set_roots(&roots);
                        }
                    }
                }
            }
            if !used_ntfs {
                let (counted, count_errors) = this.count_totals(&app, &roots);
                errors.extend(count_errors);
                for root in &roots {
                    if !Path::new(root).is_dir() {
                        errors.push(format!("无法读取磁盘 {root}"));
                        continue;
                    }
                    let base = total;
                    providers::walk::scan_root(root, &mut next, base, &mut |scanned, dir| {
                        total = scanned;
                        this.emit_progress(&app, scanned, counted, "indexing", dir);
                    });
                }
            }
            // 扫描结果为空时不覆盖旧索引，避免把可用索引替换成空快照。
            if next.is_empty() && !roots.is_empty() {
                this.scan_total.store(0, Ordering::SeqCst);
                this.runtime.lock().scan_error =
                    Some("未索引到任何文件，请重试或检查磁盘访问权限".to_string());
                this.finish_scan(&app, 0);
                return;
            }
            let saved_at = crate::models::now_ms();
            {
                let mut index = this.index.write();
                *index = next;
                index.saved_at = Some(saved_at);
            }
            this.mark_dirty();
            this.save_snapshot_now(saved_at);
            this.runtime.lock().scan_error = scan_error_of(&errors);
            this.finish_scan(&app, total);
            this.start_watch(app.clone());
        });
    }

    /// 统计所有磁盘的总条目数，期间广播「统计中」阶段进度。
    fn count_totals(&self, app: &AppHandle, roots: &[String]) -> (i64, Vec<String>) {
        let mut total = 0i64;
        let mut errors = Vec::new();
        {
            *self.scan_phase.lock() = "counting".to_string();
            self.scan_total.store(0, Ordering::SeqCst);
            self.scan_scanned.store(0, Ordering::SeqCst);
        }
        self.emit_state(app);
        for root in roots {
            let base = total;
            let mut counted = total;
            match providers::walk::count_root(root, &mut |count| {
                counted = base + count;
                self.emit_progress(app, counted, 0, "counting", Path::new(root));
            }) {
                Ok(count) => total += count,
                Err(error) => errors.push(error),
            }
            total = counted.max(total);
        }
        self.scan_total.store(total, Ordering::SeqCst);
        (total, errors)
    }

    /// 首次全盘索引：清空活动索引并分批写入，扫描过程中即可搜索到部分结果。
    fn scan_fresh(self: &Arc<Self>, app: &AppHandle, roots: &[String]) {
        {
            let mut index = self.index.write();
            *index = FilesIndex::new();
            index.set_roots(roots);
        }
        let (counted, mut errors) = self.count_totals(app, roots);
        let mut total = 0i64;
        for root in roots {
            match providers::walk::scan_root_incremental(
                root,
                &self.index,
                total,
                &mut |scanned, dir| {
                    total = scanned;
                    self.emit_progress(app, scanned, counted, "indexing", dir);
                },
            ) {
                Ok(count) => total = count,
                Err(error) => errors.push(error),
            }
        }
        if total == 0 && !roots.is_empty() {
            self.scan_total.store(0, Ordering::SeqCst);
            self.runtime.lock().scan_error =
                Some("未索引到任何文件，请重试或检查磁盘访问权限".to_string());
            self.finish_scan(app, 0);
            self.start_watch(app.clone());
            return;
        }
        let saved_at = crate::models::now_ms();
        {
            let mut index = self.index.write();
            index.saved_at = Some(saved_at);
        }
        self.mark_dirty();
        self.save_snapshot_now(saved_at);
        self.runtime.lock().scan_error = scan_error_of(&errors);
        self.finish_scan(app, total);
        self.start_watch(app.clone());
    }

    /// 统一广播扫描进度（含总数与阶段）。
    fn emit_progress(&self, app: &AppHandle, scanned: i64, total: i64, phase: &str, dir: &Path) {
        self.scan_scanned.store(scanned, Ordering::SeqCst);
        if total > 0 {
            self.scan_total.store(total, Ordering::SeqCst);
        }
        *self.scan_phase.lock() = phase.to_string();
        let current = dir.to_string_lossy().to_string();
        *self.scan_current_dir.lock() = current.clone();
        let _ = app.emit(
            "files:scan-progress",
            FileScanProgress {
                scanned,
                total,
                phase: phase.to_string(),
                current_dir: current,
                done: false,
            },
        );
    }

    fn finish_scan(&self, app: &AppHandle, total: i64) {
        self.scanning.store(false, Ordering::SeqCst);
        self.scan_current_dir.lock().clear();
        self.scan_phase.lock().clear();
        self.scan_scanned.store(total, Ordering::SeqCst);
        let _ = app.emit(
            "files:scan-progress",
            FileScanProgress {
                scanned: total,
                total: self.scan_total.load(Ordering::SeqCst),
                phase: String::new(),
                current_dir: String::new(),
                done: true,
            },
        );
        self.emit_state(app);
    }

    fn start_watch(self: &Arc<Self>, app: AppHandle) {
        #[cfg(windows)]
        {
            if self.ntfs.lock().is_some() {
                self.start_ntfs_poll(app);
                return;
            }
        }
        let roots = self.get_roots();
        if roots.is_empty() {
            *self.watcher.lock() = None;
            return;
        }
        let this = self.clone();
        let handle = app.clone();
        let result = providers::watch::start(&roots, move |paths| {
            this.apply_paths(&handle, paths);
        });
        match result {
            Ok(guard) => {
                *self.watcher.lock() = Some(guard);
            }
            Err(error) => {
                eprintln!("[files] 启动文件监听失败: {error}");
                *self.watcher.lock() = None;
            }
        }
    }

    /// NTFS 模式：每秒拉取一轮 USN 变更并应用。
    #[cfg(windows)]
    fn start_ntfs_poll(self: &Arc<Self>, app: AppHandle) {
        let generation = self.ntfs_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        std::thread::spawn(move || loop {
            if this.ntfs_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1000));
            let outcome = {
                let mut index = this.index.write();
                let mut guard = this.ntfs.lock();
                match guard.as_mut() {
                    Some(state) => providers::ntfs::poll(&mut index, state),
                    None => return,
                }
            };
            match outcome {
                providers::ntfs::PollOutcome::Unchanged => {}
                providers::ntfs::PollOutcome::Changed => {
                    this.mark_dirty();
                    this.emit_state(&app);
                    this.save_if_due();
                }
                providers::ntfs::PollOutcome::Rebuild => {
                    this.rescan(app.clone());
                    return;
                }
            }
        });
    }

    /// 应用一批监听事件：存在则更新 / 补齐，不存在则删除子树。
    fn apply_paths(self: &Arc<Self>, app: &AppHandle, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut changed = false;
        {
            let mut index = self.index.write();
            for path in paths {
                let text = path.to_string_lossy().to_string();
                match std::fs::metadata(&path) {
                    Ok(metadata) if metadata.is_dir() => {
                        let existing = index.find_path(&text).is_some();
                        let mtime = mtime_seconds(metadata.modified().ok());
                        index.upsert_path(&text, true, 0, mtime);
                        changed = true;
                        if !existing {
                            // 目录补齐：新增目录时把整棵子树写进索引。
                            let mut total = 0i64;
                            providers::walk::scan_subtree(
                                &path,
                                &mut index,
                                &mut total,
                                &mut |_, _| {},
                            );
                        }
                    }
                    Ok(metadata) => {
                        index.upsert_path(
                            &text,
                            false,
                            metadata.len(),
                            mtime_seconds(metadata.modified().ok()),
                        );
                        changed = true;
                    }
                    Err(_) => {
                        if index.remove_subtree(&text) > 0 {
                            changed = true;
                        }
                    }
                }
            }
            if index.deleted > 50_000 && index.deleted > index.len() / 4 {
                index.compact();
            }
        }
        if changed {
            self.mark_dirty();
        }
        self.emit_state(app);
        self.save_if_due();
    }

    /// 标记索引已变化：置脏并推进代际。
    fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// 立即保存一次快照（全量扫描完成时调用）。
    ///
    /// 写盘前在写锁内 `compact()` 排除墓碑；成功后若代际未变则清除脏标记。
    fn save_snapshot_now(&self, saved_at: i64) {
        let generation = self.generation.load(Ordering::SeqCst);
        let compact_in_place = self.engine() != "ntfs";
        let _write_guard = self.save_lock.lock();
        let snapshot = {
            let mut index = self.index.write();
            snapshot_for_save(&mut index, saved_at, compact_in_place)
        };
        match self.store.save_snapshot(&snapshot) {
            Ok(()) => {
                *self.last_save.lock() = saved_at;
                clear_dirty_if_unchanged(&self.dirty, &self.generation, generation);
            }
            Err(error) => eprintln!("[files] 保存索引快照失败: {error}"),
        }
    }

    /// 索引变化后按节流规则在后台单飞保存快照。
    ///
    /// 未脏、已在保存或未到 2 分钟节流窗口时直接返回，不阻塞监听线程。
    fn save_if_due(self: &Arc<Self>) {
        if !self.dirty.load(Ordering::SeqCst) || self.saving.load(Ordering::SeqCst) {
            return;
        }
        let now = crate::models::now_ms();
        if now - *self.last_save.lock() < SAVE_THROTTLE_MS {
            return;
        }
        // 单飞：只有抢到 saving 的任务负责保存，避免并发压缩同一份索引。
        if self
            .saving
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        *self.last_save.lock() = now;
        let generation = self.generation.load(Ordering::SeqCst);
        let compact_in_place = self.engine() != "ntfs";
        let index = self.index.clone();
        let store = self.store.clone();
        let dirty = self.dirty.clone();
        let generation_counter = self.generation.clone();
        let save_lock = self.save_lock.clone();
        let saving = self.saving.clone();
        // 压缩与写盘放到后台线程，监听线程只做标记与投递。
        std::thread::spawn(move || {
            let _guard = SavingGuard(saving);
            let started = std::time::Instant::now();
            let _write_guard = save_lock.lock();
            let snapshot = {
                let mut index = index.write();
                snapshot_for_save(&mut index, now, compact_in_place)
            };
            match store.save_snapshot(&snapshot) {
                Ok(()) => {
                    if !clear_dirty_if_unchanged(&dirty, &generation_counter, generation) {
                        // 保存期间又有新变更：保持脏标记，等下一轮节流再保存。
                        eprintln!("[files] 快照保存期间索引有更新，将在下一轮重试");
                    }
                    eprintln!("[files] 后台快照任务总耗时 {:?}", started.elapsed());
                }
                Err(error) => {
                    // 保存失败保留旧快照；脏标记保持，下一轮节流后重试。
                    eprintln!("[files] 保存索引快照失败: {error}");
                }
            }
        });
    }

    // ---------------- 查询 ----------------

    pub fn search(&self, query: &FileSearchQuery) -> FileSearchResult {
        let mut result = search::search(&self.index.read(), query);
        // NTFS 枚举不返回大小与时间：只为展示的 Top200 结果补一次元数据。
        for entry in &mut result.entries {
            if entry.modified_at == 0 {
                if let Ok(metadata) = std::fs::metadata(&entry.path) {
                    entry.size = metadata.len() as i64;
                    entry.modified_at = mtime_seconds(metadata.modified().ok()) as i64 * 1000;
                }
            }
        }
        result
    }

    // ---------------- 文件操作 ----------------

    pub fn is_path_allowed(&self, path: &str) -> bool {
        if path.trim().is_empty() {
            return false;
        }
        let target = PathBuf::from(path);
        let resolved_target = std::fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
        let roots = self.get_roots();
        roots.iter().any(|root| {
            let root_path = PathBuf::from(root);
            let resolved_root =
                std::fs::canonicalize(&root_path).unwrap_or_else(|_| root_path.clone());
            is_inside(&resolved_root, &resolved_target)
        })
    }

    fn resolve_entry(&self, path: &str) -> Result<FileEntry, String> {
        if path.trim().is_empty() {
            return Err("文件路径无效".to_string());
        }
        if !self.is_path_allowed(path) {
            return Err("该文件不在搜索目录内".to_string());
        }
        let target = PathBuf::from(path);
        let metadata =
            std::fs::metadata(&target).map_err(|_| "文件或文件夹不存在或已被移动".to_string())?;
        if !metadata.is_file() && !metadata.is_dir() {
            return Err("文件或文件夹不存在或已被移动".to_string());
        }
        Ok(entry_of(&target, &metadata))
    }

    pub fn preview(&self, path: &str) -> FilePreviewResult {
        let entry = match self.resolve_entry(path) {
            Ok(entry) => entry,
            Err(error) => {
                return FilePreviewResult {
                    ok: false,
                    entry: None,
                    preview: None,
                    error: Some(error),
                }
            }
        };
        if entry.kind == "folder" {
            return FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(json!({ "type": "unsupported" })),
                error: None,
            };
        }
        let url = to_app_file_url(&entry.path);
        if matches!(entry.kind.as_str(), "image" | "audio" | "video") {
            return FilePreviewResult {
                ok: true,
                entry: Some(entry.clone()),
                preview: Some(json!({ "type": entry.kind, "url": url })),
                error: None,
            };
        }
        if let Some(preview) = document_preview(&entry.extension, entry.size, &url) {
            return FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(preview),
                error: None,
            };
        }
        let text_candidate = entry.kind == "code"
            || matches!(
                entry.extension.as_str(),
                "txt" | "md" | "csv" | "log" | "ini" | "conf" | "env" | "htm" | "html" | "xml"
            );
        if !text_candidate {
            return FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(json!({ "type": "unsupported" })),
                error: None,
            };
        }
        match read_text_preview(&entry.path, entry.size.max(0) as u64) {
            Ok(Some(preview)) => FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(preview),
                error: None,
            },
            Ok(None) => FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(json!({ "type": "unsupported" })),
                error: None,
            },
            Err(error) => FilePreviewResult {
                ok: false,
                entry: Some(entry),
                preview: None,
                error: Some(error),
            },
        }
    }

    pub fn open(&self, path: &str) -> FileActionResult {
        match self.resolve_entry(path) {
            Ok(entry) => match open_with_default(&entry.path) {
                Ok(()) => FileActionResult {
                    ok: true,
                    error: None,
                },
                Err(_) => FileActionResult {
                    ok: false,
                    error: Some("无法打开该文件，请检查系统默认程序".to_string()),
                },
            },
            Err(error) => FileActionResult {
                ok: false,
                error: Some(error),
            },
        }
    }

    pub fn reveal(&self, path: &str) -> FileActionResult {
        match self.resolve_entry(path) {
            Ok(entry) => match reveal_in_file_manager(&entry.path) {
                Ok(()) => FileActionResult {
                    ok: true,
                    error: None,
                },
                Err(_) => FileActionResult {
                    ok: false,
                    error: Some("无法在文件夹中显示该文件".to_string()),
                },
            },
            Err(error) => FileActionResult {
                ok: false,
                error: Some(error),
            },
        }
    }
}

fn read_text_preview(path: &str, size: u64) -> Result<Option<Value>, String> {
    let mut file = std::fs::File::open(path).map_err(|_| "读取文件失败".to_string())?;
    let sniff_len = size.min(BINARY_SNIFF_BYTES) as usize;
    let mut sniff = vec![0u8; sniff_len];
    let read = file.read(&mut sniff).unwrap_or(0);
    if sniff[..read].contains(&0) {
        return Ok(None);
    }
    let content_len = size.min(MAX_TEXT_PREVIEW_BYTES) as usize;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "读取文件失败".to_string())?;
    let mut content = vec![0u8; content_len];
    let read = file.read(&mut content).unwrap_or(0);
    Ok(Some(json!({
        "type": "text",
        "content": String::from_utf8_lossy(&content[..read]).to_string(),
        "truncated": size > MAX_TEXT_PREVIEW_BYTES
    })))
}

/// 解析自定义协议 URL 中的绝对路径
pub fn parse_app_file_path(uri: &str) -> Option<String> {
    let parsed = url::Url::parse(uri).ok()?;
    let encoded = parsed.path().trim_start_matches('/');
    if encoded.is_empty() {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(encoded)
        .decode_utf8()
        .ok()?;
    Some(decoded.to_string())
}

/// 自定义协议的跨源响应头：渲染层 fetch 读取字节流时需要
fn app_file_cors_headers() -> Vec<(String, String)> {
    vec![("Access-Control-Allow-Origin".to_string(), "*".to_string())]
}

/// 处理 app-file 协议请求（含 Range）
pub fn handle_app_file(
    app: &AppHandle,
    uri: &str,
    range: Option<&str>,
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let Some(path) = parse_app_file_path(uri) else {
        return (400, app_file_cors_headers(), b"Bad Request".to_vec());
    };
    let Some(state) = app.try_state::<AppState>() else {
        return (500, app_file_cors_headers(), b"Internal Error".to_vec());
    };
    if !state.files.is_path_allowed(&path) {
        return (403, app_file_cors_headers(), b"Forbidden".to_vec());
    }
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => return (404, app_file_cors_headers(), b"Not Found".to_vec()),
    };
    let size = metadata.len();
    let content_type = content_type_of(&path);
    let mut headers = app_file_cors_headers();
    headers.push(("Content-Type".to_string(), content_type.to_string()));
    headers.push(("Accept-Ranges".to_string(), "bytes".to_string()));
    if let Some(range) = range.and_then(|value| parse_range(value, size)) {
        let (start, end) = range;
        let length = end - start + 1;
        headers.push(("Content-Length".to_string(), length.to_string()));
        headers.push((
            "Content-Range".to_string(),
            format!("bytes {start}-{end}/{size}"),
        ));
        let mut file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(_) => return (500, app_file_cors_headers(), b"Internal Error".to_vec()),
        };
        if file.seek(SeekFrom::Start(start)).is_err() {
            return (500, app_file_cors_headers(), b"Internal Error".to_vec());
        }
        let mut buffer = vec![0u8; length as usize];
        let read = file.read(&mut buffer).unwrap_or(0);
        buffer.truncate(read);
        return (206, headers, buffer);
    }
    headers.push(("Content-Length".to_string(), size.to_string()));
    match std::fs::read(&path) {
        Ok(data) => (200, headers, data),
        Err(_) => (500, app_file_cors_headers(), b"Internal Error".to_vec()),
    }
}

pub fn parse_range(header: &str, size: u64) -> Option<(u64, u64)> {
    if size == 0 || !header.starts_with("bytes=") || header.contains(',') {
        return None;
    }
    let spec = &header[6..];
    let dash = spec.find('-')?;
    let start_text = spec[..dash].trim();
    let end_text = spec[dash + 1..].trim();
    if start_text.is_empty() {
        let suffix: u64 = end_text.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((size.saturating_sub(suffix), size - 1));
    }
    let start: u64 = start_text.parse().ok()?;
    if start >= size {
        return None;
    }
    if end_text.is_empty() {
        return Some((start, size - 1));
    }
    let end: u64 = end_text.parse().ok()?;
    if end < start {
        return None;
    }
    Some((start, end.min(size - 1)))
}

// ---------------- 命令 ----------------

#[tauri::command]
pub async fn files_get_state(state: State<'_, AppState>) -> Result<FileSearchState, String> {
    let files = state.files.clone();
    tauri::async_runtime::spawn_blocking(move || files.state())
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn files_search(
    state: State<'_, AppState>,
    query: FileSearchQuery,
) -> Result<FileSearchResult, String> {
    let files = state.files.clone();
    tauri::async_runtime::spawn_blocking(move || files.search(&query))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn files_rescan(app: AppHandle, state: State<'_, AppState>) -> FileSearchState {
    state.files.rescan(app.clone());
    state.files.state()
}

#[tauri::command]
pub async fn files_preview(
    state: State<'_, AppState>,
    path: String,
) -> Result<FilePreviewResult, String> {
    let files = state.files.clone();
    tauri::async_runtime::spawn_blocking(move || files.preview(&path))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn files_open(state: State<'_, AppState>, path: String) -> FileActionResult {
    state.files.open(&path)
}

#[tauri::command]
pub fn files_reveal(state: State<'_, AppState>, path: String) -> FileActionResult {
    state.files.reveal(&path)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileServiceStatus {
    /// 索引服务是否可用（已安装且运行中）
    pub available: bool,
    /// 'ntfs' 或 'walker'
    pub engine: String,
}

#[tauri::command]
pub async fn files_service_status(state: State<'_, AppState>) -> Result<FileServiceStatus, String> {
    // 直接读取运行时引擎状态，不再阻塞主线程做管道 ping。
    let engine = state.files.engine();
    Ok(FileServiceStatus {
        available: engine == "ntfs",
        engine,
    })
}

#[tauri::command]
pub async fn files_install_service(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<FileActionResult, String> {
    let files = state.files.clone();
    tauri::async_runtime::spawn_blocking(move || files.install_service(&app))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn files_uninstall_service() -> Result<FileActionResult, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        {
            match win_svc::run_elevated("--uninstall") {
                Ok(()) => FileActionResult {
                    ok: true,
                    error: None,
                },
                Err(error) => FileActionResult {
                    ok: false,
                    error: Some(error),
                },
            }
        }
        #[cfg(not(windows))]
        {
            FileActionResult {
                ok: false,
                error: Some("索引服务仅支持 Windows".to_string()),
            }
        }
    })
    .await
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_kind_by_extension() {
        assert_eq!(file_kind_of("a.tar.gz"), "archive");
        assert_eq!(file_kind_of("photo.JPG"), "image");
        assert_eq!(file_kind_of("main.rs"), "code");
        assert_eq!(file_kind_of(".env"), "other");
        assert_eq!(file_kind_of("noext"), "other");
        assert_eq!(file_extension_of("a.b/c.PDF"), "pdf");
    }

    #[test]
    fn range_parsing() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=10-", 100), Some((10, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=90-200", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=200-", 100), None);
        assert_eq!(parse_range("bytes=0-9,20-29", 100), None);
        assert_eq!(parse_range("none", 100), None);
    }

    #[test]
    fn app_file_path_roundtrip() {
        let url = to_app_file_url("/Users/demo/图片 1.png");
        assert!(url.contains("%2F"));
        let parsed = parse_app_file_path(&url).unwrap();
        assert_eq!(parsed, "/Users/demo/图片 1.png");
    }

    #[test]
    fn document_preview_kind_mapping() {
        assert_eq!(document_preview_kind("pdf"), Some("pdf"));
        assert_eq!(document_preview_kind("docx"), Some("docx"));
        assert_eq!(document_preview_kind("xlsx"), Some("sheet"));
        assert_eq!(document_preview_kind("xls"), Some("sheet"));
        assert_eq!(document_preview_kind("PDF"), Some("pdf"));
        assert_eq!(document_preview_kind("Docx"), Some("docx"));
        assert_eq!(document_preview_kind("XLSX"), Some("sheet"));
        assert_eq!(document_preview_kind("doc"), None);
        assert_eq!(document_preview_kind("ppt"), None);
        assert_eq!(document_preview_kind("pptx"), None);
        assert_eq!(document_preview_kind("rtf"), None);
        assert_eq!(document_preview_kind("odt"), None);
        assert_eq!(document_preview_kind(""), None);
    }

    #[test]
    fn document_preview_json() {
        let url = "http://app-file.localhost/demo";
        let normal = document_preview("pdf", 1024, url).unwrap();
        assert_eq!(normal["type"], "pdf");
        assert_eq!(normal["url"], url);
        assert_eq!(
            document_preview("xlsx", 1024, url).unwrap()["type"],
            "sheet"
        );
        assert!(document_preview("doc", 1024, url).is_none());

        let too_large =
            document_preview("docx", MAX_DOCUMENT_PREVIEW_BYTES as i64 + 1, url).unwrap();
        assert_eq!(too_large["type"], "unsupported");
        assert!(too_large["reason"].as_str().unwrap().contains("文件过大"));

        let negative = document_preview("pdf", -1, url).unwrap();
        assert_eq!(negative["type"], "pdf");
    }

    #[test]
    fn document_content_types() {
        assert_eq!(content_type_of("a.pdf"), "application/pdf");
        assert_eq!(
            content_type_of("a.docx"),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert_eq!(
            content_type_of("a.xlsx"),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        );
        assert_eq!(content_type_of("a.xls"), "application/vnd.ms-excel");
        assert_eq!(content_type_of("a.csv"), "text/csv; charset=utf-8");
    }

    #[test]
    fn index_search_ranks_and_counts() {
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let root = index.root_id(0);
        index.insert_child(root, "docs", true, 0, 0);
        let docs = index.find_child(root, "docs").unwrap();
        index.insert_child(docs, "年度报告.docx", false, 10, 100);
        index.insert_child(docs, "年度报告-草稿.docx", false, 10, 200);
        index.insert_child(docs, "Readme.md", false, 10, 300);
        let result = search::search(
            &index,
            &FileSearchQuery {
                keyword: "报告".to_string(),
                kind: None,
                limit: None,
            },
        );
        assert_eq!(result.total, 2);
        assert_eq!(result.counts.document, 2);
        assert_eq!(result.entries.len(), 2);
        assert!(result.entries[0].name.starts_with("年度报告"));

        let empty = search::search(
            &index,
            &FileSearchQuery {
                keyword: "   ".to_string(),
                kind: None,
                limit: None,
            },
        );
        assert_eq!(empty.total, 0);
    }

    #[test]
    fn walk_indexes_temp_directory() {
        let root = std::env::temp_dir().join(format!("rfidx-walk-{}", std::process::id()));
        let docs = root.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("年度报告.docx"), b"x").unwrap();
        std::fs::write(root.join("Readme.md"), b"x").unwrap();
        let mut index = FilesIndex::new();
        index.set_roots(&[root.to_string_lossy().to_string()]);
        let mut total = 0i64;
        providers::walk::scan_root(&root.to_string_lossy(), &mut index, 0, &mut |scanned, _| {
            total = scanned;
        });
        assert!(total >= 3, "至少索引根目录、docs 与两个文件");
        let result = search::search(
            &index,
            &FileSearchQuery {
                keyword: "报告".to_string(),
                kind: None,
                limit: None,
            },
        );
        assert_eq!(result.total, 1);
        assert!(result.entries[0].path.contains("年度报告.docx"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_error_has_no_limit_message() {
        assert_eq!(scan_error_of(&[]), None);
        let message = scan_error_of(&["无法读取磁盘 D:\\".to_string()]).unwrap();
        assert!(message.contains("无法读取磁盘"));
        assert!(!message.contains("文件过多"));
    }

    #[test]
    fn index_warning_thresholds() {
        assert!(index_warning_of(1_000, 1_000).is_none());
        assert!(index_warning_of(INDEX_WARNING_ENTRIES, INDEX_MEMORY_WARNING_BYTES).is_none());
        assert!(index_warning_of(INDEX_WARNING_ENTRIES + 1, 0).is_some());
        assert!(index_warning_of(0, INDEX_MEMORY_WARNING_BYTES + 1).is_some());
    }

    #[test]
    fn estimate_index_bytes_grows_with_entries() {
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let root = index.root_id(0);
        let empty = estimate_index_bytes(&index);
        index.insert_child(root, "a.txt", false, 1, 1);
        assert!(estimate_index_bytes(&index) > empty);
    }

    #[test]
    fn dirty_clears_only_without_new_generation() {
        let dirty = AtomicBool::new(true);
        let generation = AtomicU64::new(3);
        assert!(!clear_dirty_if_unchanged(&dirty, &generation, 2));
        assert!(dirty.load(Ordering::SeqCst), "保存期间有新变更时保持脏");
        assert!(clear_dirty_if_unchanged(&dirty, &generation, 3));
        assert!(!dirty.load(Ordering::SeqCst));
    }

    fn temp_service(tag: &str) -> (Arc<FileService>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rfidx-svc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(Db::open_in_memory().unwrap());
        (Arc::new(FileService::new(db, &dir)), dir)
    }

    #[test]
    fn idle_service_does_not_save() {
        let (service, dir) = temp_service("idle");
        service.save_if_due();
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(
            !dir.join("files-index")
                .join(snapshot::SNAPSHOT_FILE)
                .exists(),
            "索引未变化时不应写快照"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dirty_index_is_saved_in_background() {
        let (service, dir) = temp_service("dirty");
        {
            let mut index = service.index.write();
            index.set_roots(&["/tmp/root".to_string()]);
            let root = index.root_id(0);
            index.insert_child(root, "a.txt", false, 1, 1);
        }
        service.mark_dirty();
        service.save_if_due();
        for _ in 0..200 {
            if !service.saving.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!service.saving.load(Ordering::SeqCst), "后台保存应已结束");
        assert!(
            !service.dirty.load(Ordering::SeqCst),
            "保存成功后应清除脏标记"
        );
        assert!(dir
            .join("files-index")
            .join(snapshot::SNAPSHOT_FILE)
            .exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compacted_snapshot_excludes_deleted_entries() {
        let mut index = FilesIndex::new();
        index.set_roots(&["/tmp/root".to_string()]);
        let root = index.root_id(0);
        let docs = index.insert_child(root, "docs", true, 0, 0);
        index.insert_child(docs, "keep.md", false, 10, 1);
        let old = index.insert_child(root, "old", true, 0, 0);
        index.insert_child(old, "gone.txt", false, 10, 1);
        index.remove_subtree("/tmp/root/old");
        assert!(index.deleted > 0);
        index.compact();
        let snapshot = index.to_snapshot(1);
        assert!(snapshot.entries.iter().all(|entry| !entry.is_deleted()));
        let mut loaded = FilesIndex::from_snapshot(snapshot).unwrap();
        assert!(loaded.find_path("/tmp/root/docs/keep.md").is_some());
        assert!(loaded.find_path("/tmp/root/old").is_none());
    }
}
