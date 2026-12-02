use crate::db::Db;
use crate::models::now_ms;
use crate::modules::settings::{open_with_default, reveal_in_file_manager};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

pub const MAX_RESULTS: i64 = 200;
pub const MAX_TEXT_PREVIEW_BYTES: u64 = 204800;
pub const BINARY_SNIFF_BYTES: u64 = 8192;
pub const RESCAN_INTERVAL_MS: i64 = 1_800_000;
pub const FILE_INDEX_VERSION: i64 = 1;
const ROOTS_KEY: &str = "file_search_roots";
const INDEXED_AT_KEY: &str = "file_search_indexed_at";
const INDEX_VERSION_KEY: &str = "file_search_index_version";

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

impl FileCounts {
    fn add(&mut self, kind: &str, count: i64) {
        match kind {
            "folder" => self.folder = count,
            "image" => self.image = count,
            "document" => self.document = count,
            "video" => self.video = count,
            "audio" => self.audio = count,
            "archive" => self.archive = count,
            "code" => self.code = count,
            _ => self.other = count,
        }
    }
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
    pub scan_current_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileScanProgress {
    pub scanned: i64,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRootsResult {
    pub canceled: bool,
    pub roots: Vec<String>,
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

pub fn file_extension_of(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rfind('.') {
        Some(index) if index > 0 => base[index + 1..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn file_kind_of(name: &str) -> &'static str {
    let extension = file_extension_of(name);
    if extension.is_empty() {
        return "other";
    }
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "avif" => "image",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "odt"
        | "ods" | "odp" | "epub" | "pages" | "numbers" | "key" | "wps" => "document",
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg" | "ts"
        | "3gp" => "video",
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" | "mid" | "midi" => "audio",
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "dmg" => "archive",
        "js" | "jsx" | "tsx" | "vue" | "py" | "java" | "c" | "cpp" | "h" | "cc" | "hpp" | "cs"
        | "go" | "rs" | "rb" | "php" | "swift" | "kt" | "kts" | "scala" | "sh" | "bash" | "zsh"
        | "ps1" | "sql" | "html" | "htm" | "css" | "scss" | "sass" | "less" | "json" | "jsonc"
        | "yaml" | "yml" | "xml" | "toml" | "ini" | "conf" | "env" | "bat" | "cmd" | "lua"
        | "r" | "dart" => "code",
        _ => "other",
    }
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn trim_trailing_sep(path: &str) -> String {
    let mut value = path.trim().to_string();
    while value.ends_with('/') || value.ends_with('\\') {
        value.pop();
    }
    value
}

fn like_path_patterns(root: &str) -> Vec<String> {
    let base = trim_trailing_sep(root);
    let mut patterns = Vec::new();
    for delimiter in ['/', '\\'] {
        let trimmed = base.trim_end_matches(delimiter);
        let pattern = format!("{}%", escape_like(&format!("{trimmed}{delimiter}")));
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    patterns
}

fn is_inside(root: &Path, target: &Path) -> bool {
    target == root
        || target
            .strip_prefix(root)
            .map(|rest| !rest.as_os_str().is_empty())
            .unwrap_or(false)
}

fn to_app_file_url(path: &str) -> String {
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
        "txt" | "md" | "csv" | "log" | "ini" | "conf" | "env" | "htm" | "html" | "xml" | "json"
        | "yml" | "yaml" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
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
        modified_at: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0),
    }
}

pub struct FileService {
    pub db: Arc<Db>,
    scanning: AtomicBool,
    scan_scanned: MutexValue,
    scan_current_dir: MutexString,
}

struct MutexValue(std::sync::Mutex<i64>);
struct MutexString(std::sync::Mutex<String>);

fn row_to_file_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileEntry> {
    Ok(FileEntry {
        path: row.get(0)?,
        name: row.get(1)?,
        dir: row.get(2)?,
        extension: row.get(3)?,
        kind: row.get(4)?,
        size: row.get(5)?,
        modified_at: row.get(6)?,
    })
}

impl FileService {
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            db,
            scanning: AtomicBool::new(false),
            scan_scanned: MutexValue(std::sync::Mutex::new(0)),
            scan_current_dir: MutexString(std::sync::Mutex::new(String::new())),
        }
    }

    pub fn get_roots(&self) -> Vec<String> {
        let Some(text) = self.db.read_setting(ROOTS_KEY) else {
            return Vec::new();
        };
        let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) else {
            return Vec::new();
        };
        let mut roots = Vec::new();
        for item in items {
            if let Some(value) = item.as_str() {
                let trimmed = value.trim().to_string();
                if !trimmed.is_empty() && !roots.contains(&trimmed) {
                    roots.push(trimmed);
                }
            }
        }
        roots
    }

    pub fn set_roots(&self, roots: &[String]) -> Vec<String> {
        let mut normalized = Vec::new();
        for item in roots {
            let trimmed = item.trim().to_string();
            if !trimmed.is_empty() && !normalized.contains(&trimmed) {
                normalized.push(trimmed);
            }
        }
        let _ = self.db.write_setting(
            ROOTS_KEY,
            &serde_json::to_string(&normalized).unwrap_or_else(|_| "[]".into()),
        );
        normalized
    }

    fn remove_root_rows(&self, root: &str) {
        let conn = self.db.conn();
        let _ = conn.execute("DELETE FROM file_index WHERE root = ?", [root]);
        for pattern in like_path_patterns(root) {
            let _ = conn.execute(
                "DELETE FROM file_index WHERE path LIKE ? ESCAPE '\\'",
                [pattern],
            );
        }
    }

    pub fn remove_root(&self, root: &str) -> FileSearchState {
        let target = root.trim();
        let next: Vec<String> = self
            .get_roots()
            .into_iter()
            .filter(|item| item != target)
            .collect();
        self.set_roots(&next);
        self.remove_root_rows(target);
        self.state()
    }

    pub fn index_count(&self) -> i64 {
        self.db
            .conn()
            .query_row("SELECT COUNT(*) FROM file_index", [], |row| row.get(0))
            .unwrap_or(0)
    }

    fn setting_number(&self, key: &str) -> Option<i64> {
        self.db
            .read_setting(key)
            .and_then(|text| serde_json::from_str::<i64>(&text).ok())
    }

    pub fn indexed_at(&self) -> Option<i64> {
        self.setting_number(INDEXED_AT_KEY)
    }

    fn index_version(&self) -> Option<i64> {
        self.setting_number(INDEX_VERSION_KEY)
    }

    pub fn state(&self) -> FileSearchState {
        FileSearchState {
            roots: self.get_roots(),
            indexed_count: self.index_count(),
            indexed_at: self.indexed_at(),
            scanning: self.scanning.load(Ordering::SeqCst),
            scan_scanned: *self.scan_scanned.0.lock().unwrap(),
            scan_current_dir: self.scan_current_dir.0.lock().unwrap().clone(),
        }
    }

    pub fn search(&self, query: &FileSearchQuery) -> FileSearchResult {
        let started = std::time::Instant::now();
        let keyword = query.keyword.trim();
        if keyword.is_empty() {
            return FileSearchResult {
                entries: Vec::new(),
                total: 0,
                took_ms: 0,
                counts: FileCounts::default(),
            };
        }
        let kind = query
            .kind
            .clone()
            .filter(|kind| kind != "all" && FILE_KINDS.contains(&kind.as_str()));
        let limit = query
            .limit
            .filter(|value| *value > 0)
            .unwrap_or(MAX_RESULTS)
            .min(MAX_RESULTS);
        let lowered = keyword.to_lowercase();
        let contains = format!("%{}%", escape_like(&lowered));
        let prefix = format!("{}%", escape_like(&lowered));
        let mut counts = FileCounts::default();
        let conn = self.db.conn();
        if let Ok(mut statement) = conn.prepare(
            "SELECT kind, COUNT(*) FROM file_index WHERE name_lower LIKE ? ESCAPE '\\' GROUP BY kind",
        ) {
            if let Ok(rows) = statement.query_map([&contains], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            }) {
                for row in rows.flatten() {
                    counts.add(&row.0, row.1);
                }
            }
        }
        let kind_clause = if kind.is_some() { " AND kind = ?" } else { "" };
        let total: i64 = if let Some(kind) = &kind {
            conn.query_row(
                &format!(
                    "SELECT COUNT(*) FROM file_index WHERE name_lower LIKE ? ESCAPE '\\'{kind_clause}"
                ),
                rusqlite::params![contains, kind],
                |row| row.get(0),
            )
            .unwrap_or(0)
        } else {
            conn.query_row(
                &format!(
                    "SELECT COUNT(*) FROM file_index WHERE name_lower LIKE ? ESCAPE '\\'{kind_clause}"
                ),
                [&contains],
                |row| row.get(0),
            )
            .unwrap_or(0)
        };
        let sql = format!(
            "SELECT path, name, dir, extension, kind, size, modified_at FROM file_index
             WHERE name_lower LIKE ? ESCAPE '\\'{kind_clause}
             ORDER BY CASE WHEN name_lower = ? THEN 0 WHEN name_lower LIKE ? ESCAPE '\\' THEN 1 ELSE 2 END,
                      modified_at DESC, name_lower ASC LIMIT ?"
        );
        let mut entries = Vec::new();
        if let Ok(mut statement) = conn.prepare(&sql) {
            let mapped = if let Some(kind) = &kind {
                statement.query_map(
                    rusqlite::params![contains, kind, lowered, prefix, limit],
                    row_to_file_entry,
                )
            } else {
                statement.query_map(
                    rusqlite::params![contains, lowered, prefix, limit],
                    row_to_file_entry,
                )
            };
            if let Ok(rows) = mapped {
                entries.extend(rows.flatten());
            }
        }
        FileSearchResult {
            entries,
            total,
            took_ms: started.elapsed().as_millis() as i64,
            counts,
        }
    }

    pub fn add_roots(&self, paths: Vec<String>) -> FileSearchState {
        let existing = self.get_roots();
        let mut seen: std::collections::HashSet<String> =
            existing.iter().map(|root| normalize_key(root)).collect();
        let mut accepted = Vec::new();
        for item in paths {
            let trimmed = item.trim().to_string();
            if trimmed.is_empty() {
                continue;
            }
            let path = PathBuf::from(&trimmed);
            if !path.is_absolute() || !path.is_dir() {
                continue;
            }
            let key = normalize_key(&trimmed);
            if seen.insert(key) {
                accepted.push(trimmed);
            }
        }
        if !accepted.is_empty() {
            let mut next = existing;
            next.extend(accepted);
            self.set_roots(&next);
        }
        self.state()
    }

    pub fn start_if_stale(&self, app: AppHandle) {
        let roots = self.get_roots();
        let stale = self
            .indexed_at()
            .map(|at| now_ms() - at >= RESCAN_INTERVAL_MS)
            .unwrap_or(true)
            || self.index_version() != Some(FILE_INDEX_VERSION);
        if !roots.is_empty() && stale {
            self.rescan(app);
        }
    }

    pub fn rescan(&self, app: AppHandle) {
        if self.scanning.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.scan_scanned.0.lock().unwrap() = 0;
        self.scan_current_dir.0.lock().unwrap().clear();
        let state = self.state();
        let _ = app.emit("files:state-changed", state);
        let db = self.db.clone();
        let roots = self.get_roots();
        let scanned = Arc::new(std::sync::atomic::AtomicI64::new(0));
        let scanned_clone = scanned.clone();
        let service_scanning = Arc::new(AtomicBool::new(true));
        let _ = &service_scanning;
        let handle = app.clone();
        let scanned_for_thread = scanned_clone.clone();
        std::thread::spawn(move || {
            let run_token = now_ms();
            for root in &roots {
                let root_path = PathBuf::from(root);
                if !root_path.is_dir() {
                    continue;
                }
                let walker = walkdir::WalkDir::new(&root_path)
                    .follow_links(false)
                    .into_iter()
                    .filter_entry(|entry| {
                        if entry.depth() == 0 {
                            return true;
                        }
                        let name = entry.file_name().to_string_lossy();
                        if entry.file_type().is_symlink() {
                            return false;
                        }
                        if entry.file_type().is_dir() && should_skip_dir(&name) {
                            return false;
                        }
                        true
                    });
                let mut batch: Vec<FileEntry> = Vec::new();
                for entry in walker.filter_map(|item| item.ok()) {
                    if entry.depth() == 0 {
                        continue;
                    }
                    let path = entry.path();
                    let Ok(metadata) = entry.metadata() else {
                        continue;
                    };
                    if !metadata.is_file() && !metadata.is_dir() {
                        continue;
                    }
                    let file_entry = entry_of(path, &metadata);
                    batch.push(file_entry);
                    let count = scanned_for_thread.fetch_add(1, Ordering::SeqCst) + 1;
                    if count % 200 == 0 {
                        let current_dir = path
                            .parent()
                            .map(|parent| parent.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let _ = handle.emit(
                            "files:scan-progress",
                            FileScanProgress {
                                scanned: count,
                                current_dir,
                                done: false,
                            },
                        );
                        flush_batch(&db, root, run_token, &mut batch);
                    }
                }
                flush_batch(&db, root, run_token, &mut batch);
                let conn = db.conn();
                let _ = conn.execute(
                    "DELETE FROM file_index WHERE root = ? AND run_token != ?",
                    rusqlite::params![root, run_token],
                );
            }
            {
                let conn = db.conn();
                let now = now_ms();
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
                    rusqlite::params![INDEXED_AT_KEY, now.to_string()],
                );
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
                    rusqlite::params![INDEX_VERSION_KEY, FILE_INDEX_VERSION.to_string()],
                );
            }
            let _ = handle.emit(
                "files:scan-progress",
                FileScanProgress {
                    scanned: scanned_for_thread.load(Ordering::SeqCst),
                    current_dir: String::new(),
                    done: true,
                },
            );
            if let Some(state) = handle.try_state::<AppState>() {
                state
                    .files
                    .finish_scan(&handle, scanned_for_thread.load(Ordering::SeqCst));
            }
        });
    }

    pub fn finish_scan(&self, app: &AppHandle, scanned: i64) {
        self.scanning.store(false, Ordering::SeqCst);
        *self.scan_scanned.0.lock().unwrap() = scanned;
        self.scan_current_dir.0.lock().unwrap().clear();
        let state = self.state();
        let _ = app.emit("files:state-changed", state);
    }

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
        if entry.kind == "image" {
            return FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(json!({ "type": "image", "url": url })),
                error: None,
            };
        }
        if entry.kind == "audio" {
            return FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(json!({ "type": "audio", "url": url })),
                error: None,
            };
        }
        if entry.kind == "video" {
            return FilePreviewResult {
                ok: true,
                entry: Some(entry),
                preview: Some(json!({ "type": "video", "url": url })),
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

fn normalize_key(path: &str) -> String {
    if cfg!(target_os = "macos") || cfg!(target_os = "windows") {
        path.to_lowercase()
    } else {
        path.to_string()
    }
}

fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "node_modules"
                | ".git"
                | ".svn"
                | ".hg"
                | "__pycache__"
                | ".cache"
                | "$RECYCLE.BIN"
                | "System Volume Information"
        )
}

fn flush_batch(db: &Arc<Db>, root: &str, run_token: i64, batch: &mut Vec<FileEntry>) {
    if batch.is_empty() {
        return;
    }
    let conn = db.conn();
    let _ = conn.execute_batch("BEGIN");
    {
        let Ok(mut statement) = conn.prepare(
            "INSERT OR REPLACE INTO file_index (path, root, name, name_lower, dir, extension, kind, size, modified_at, run_token) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        ) else {
            batch.clear();
            return;
        };
        for entry in batch.iter() {
            let _ = statement.execute(rusqlite::params![
                entry.path,
                root,
                entry.name,
                entry.name.to_lowercase(),
                entry.dir,
                entry.extension,
                entry.kind,
                entry.size,
                entry.modified_at,
                run_token
            ]);
        }
    }
    let _ = conn.execute_batch("COMMIT");
    batch.clear();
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

fn emit_state(app: &AppHandle, service: &FileService) {
    let _ = app.emit("files:state-changed", service.state());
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

/// 处理 app-file 协议请求（含 Range）
pub fn handle_app_file(
    app: &AppHandle,
    uri: &str,
    range: Option<&str>,
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let Some(path) = parse_app_file_path(uri) else {
        return (400, Vec::new(), b"Bad Request".to_vec());
    };
    let Some(state) = app.try_state::<AppState>() else {
        return (500, Vec::new(), b"Internal Error".to_vec());
    };
    if !state.files.is_path_allowed(&path) {
        return (403, Vec::new(), b"Forbidden".to_vec());
    }
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => return (404, Vec::new(), b"Not Found".to_vec()),
    };
    let size = metadata.len();
    let content_type = content_type_of(&path);
    let mut headers = vec![
        ("Content-Type".to_string(), content_type.to_string()),
        ("Accept-Ranges".to_string(), "bytes".to_string()),
    ];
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
            Err(_) => return (500, Vec::new(), b"Internal Error".to_vec()),
        };
        if file.seek(SeekFrom::Start(start)).is_err() {
            return (500, Vec::new(), b"Internal Error".to_vec());
        }
        let mut buffer = vec![0u8; length as usize];
        let read = file.read(&mut buffer).unwrap_or(0);
        buffer.truncate(read);
        return (206, headers, buffer);
    }
    headers.push(("Content-Length".to_string(), size.to_string()));
    match std::fs::read(&path) {
        Ok(data) => (200, headers, data),
        Err(_) => (500, Vec::new(), b"Internal Error".to_vec()),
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
pub fn files_get_state(state: State<'_, AppState>) -> FileSearchState {
    state.files.state()
}

#[tauri::command]
pub fn files_search(state: State<'_, AppState>, query: FileSearchQuery) -> FileSearchResult {
    state.files.search(&query)
}

#[tauri::command]
pub fn files_add_roots(app: AppHandle, state: State<'_, AppState>) -> FileRootsResult {
    let Some(folders) = app.dialog().file().blocking_pick_folders() else {
        return FileRootsResult {
            canceled: true,
            roots: state.files.get_roots(),
            error: None,
        };
    };
    let mut paths = Vec::new();
    for folder in folders {
        match folder.into_path() {
            Ok(path) => paths.push(path.to_string_lossy().to_string()),
            Err(error) => {
                return FileRootsResult {
                    canceled: false,
                    roots: state.files.get_roots(),
                    error: Some(error.to_string()),
                }
            }
        }
    }
    let next = state.files.add_roots(paths);
    if !next.roots.is_empty() {
        state.files.rescan(app.clone());
    }
    emit_state(&app, &state.files);
    FileRootsResult {
        canceled: false,
        roots: next.roots,
        error: None,
    }
}

#[tauri::command]
pub fn files_remove_root(
    app: AppHandle,
    state: State<'_, AppState>,
    root: String,
) -> FileSearchState {
    let next = state.files.remove_root(&root);
    emit_state(&app, &state.files);
    next
}

#[tauri::command]
pub fn files_rescan(app: AppHandle, state: State<'_, AppState>) -> FileSearchState {
    state.files.rescan(app.clone());
    state.files.state()
}

#[tauri::command]
pub fn files_preview(state: State<'_, AppState>, path: String) -> FilePreviewResult {
    state.files.preview(&path)
}

#[tauri::command]
pub fn files_open(state: State<'_, AppState>, path: String) -> FileActionResult {
    state.files.open(&path)
}

#[tauri::command]
pub fn files_reveal(state: State<'_, AppState>, path: String) -> FileActionResult {
    state.files.reveal(&path)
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
    fn like_escape_handles_wildcards() {
        assert_eq!(escape_like("a%b_c\\d"), "a\\%b\\_c\\\\d");
        assert!(like_path_patterns("/Users/demo").contains(&"/Users/demo/%".to_string()));
    }

    #[test]
    fn app_file_path_roundtrip() {
        let url = to_app_file_url("/Users/demo/图片 1.png");
        assert!(url.contains("%2F"));
        let parsed = parse_app_file_path(&url).unwrap();
        assert_eq!(parsed, "/Users/demo/图片 1.png");
    }
}
