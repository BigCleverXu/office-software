use crate::db::Db;
use crate::models::*;
use crate::modules::backup::{self, ConflictStrategy};
use crate::state::{platform_id, AppState};
use rusqlite::OptionalExtension;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;

const TRANSFER_PROGRESS_EVENT: &str = "settings:transfer-progress";
const OPERATION_EXPORT: &str = "export";
const OPERATION_IMPORT: &str = "import";
/// 一次性迁移标记：存在即表示已为老用户补充过 tasks 模块。
const TASKS_MODULE_MIGRATION_KEY: &str = "tasks_module_introduced";
/// 一次性迁移标记：存在即表示已为老用户补充过 convert 模块。
const CONVERT_MODULE_MIGRATION_KEY: &str = "convert_module_migration";
/// 一次性迁移标记：存在即表示已为老用户补充过 deskmate 模块。
const DESKMATE_MODULE_MIGRATION_KEY: &str = "deskmate_module_migration";

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferProgressPayload {
    operation: &'static str,
    stage: &'static str,
    percent: i64,
    message: String,
}

fn emit_transfer_progress(
    app: &AppHandle,
    operation: &'static str,
    stage: &'static str,
    percent: i64,
    message: impl Into<String>,
) {
    let _ = app.emit(
        TRANSFER_PROGRESS_EVENT,
        TransferProgressPayload {
            operation,
            stage,
            percent: percent.clamp(0, 100),
            message: message.into(),
        },
    );
}

fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} B", value)
    }
}

#[derive(Clone)]
pub struct SettingsStore {
    pub db: Arc<Db>,
}

impl SettingsStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn get(&self) -> AppSettings {
        // 作用域内持有连接，读取后立即释放，避免后续写设置时再次加锁。
        let raw: Option<String> = {
            let conn = self.db.conn();
            conn.query_row("SELECT value FROM settings WHERE key = 'app'", [], |row| {
                row.get(0)
            })
            .optional()
            .ok()
            .flatten()
        };
        let mut settings =
            match raw.and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) {
                Some(value) => normalize_app_settings(&value),
                None => AppSettings::default(),
            };
        self.ensure_tasks_module(&mut settings);
        self.ensure_convert_module(&mut settings);
        self.ensure_deskmate_module(&mut settings);
        settings
    }

    /// 一次性为升级用户补充 `tasks` 模块：写入迁移标记后不再强制显示，
    /// 尊重用户主动隐藏的选择。
    fn ensure_tasks_module(&self, settings: &mut AppSettings) {
        self.ensure_module(settings, "tasks", TASKS_MODULE_MIGRATION_KEY);
    }

    /// 一次性为升级用户补充 `convert` 模块，规则与 `tasks` 一致。
    fn ensure_convert_module(&self, settings: &mut AppSettings) {
        self.ensure_module(settings, "convert", CONVERT_MODULE_MIGRATION_KEY);
    }

    /// 一次性为升级用户补充 `deskmate` 模块，规则与 `tasks` 一致。
    fn ensure_deskmate_module(&self, settings: &mut AppSettings) {
        self.ensure_module(settings, "deskmate", DESKMATE_MODULE_MIGRATION_KEY);
    }

    fn ensure_module(&self, settings: &mut AppSettings, module_id: &str, migration_key: &str) {
        if self.db.read_setting(migration_key).is_some() {
            return;
        }
        let mut modules = settings.visible_modules.clone();
        if !modules.iter().any(|id| id == module_id) {
            modules.push(module_id.to_string());
        }
        settings.visible_modules = normalize_visible_modules(&serde_json::json!(modules));
        let Ok(text) = serde_json::to_string(settings) else {
            return;
        };
        if self.db.write_setting("app", &text).is_ok() {
            let _ = self.db.write_setting(migration_key, "1");
        }
    }

    pub fn update(&self, patch: &serde_json::Value) -> AppSettings {
        let current = self.get();
        let mut merged = serde_json::to_value(&current).unwrap_or(serde_json::json!({}));
        if let (Some(target), Some(source)) = (merged.as_object_mut(), patch.as_object()) {
            for (key, value) in source {
                target.insert(key.clone(), value.clone());
            }
        }
        let next = normalize_app_settings(&merged);
        if let Ok(text) = serde_json::to_string(&next) {
            let _ = self.db.write_setting("app", &text);
        }
        next
    }
}

pub(crate) fn view_state(state: &AppState) -> SettingsViewState {
    SettingsViewState {
        settings: state.settings.get(),
        app_version: state.app_version.clone(),
        data_dir: state.data_dir.to_string_lossy().to_string(),
        auto_launch_supported: true,
        platform: platform_id(),
    }
}

/// 广播最新设置快照，供快捷键等旁路服务在不持有 `State` 时通知前端。
pub(crate) fn emit_settings_changed(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let _ = app.emit("settings:changed", view_state(&state));
}

#[tauri::command]
pub fn settings_get(state: State<'_, AppState>) -> SettingsViewState {
    view_state(&state)
}

#[tauri::command]
pub fn settings_update(
    app: AppHandle,
    state: State<'_, AppState>,
    mut patch: serde_json::Value,
) -> SettingsViewState {
    // 快捷键需真正注册到系统，只能走 shortcuts_* 命令，这里忽略该字段。
    if let Some(object) = patch.as_object_mut() {
        object.remove("globalShortcut");
    }
    let before = state.settings.get();
    let next = state.settings.update(&patch);
    if before.launch_at_login != next.launch_at_login {
        let manager = app.autolaunch();
        let _ = if next.launch_at_login {
            manager.enable()
        } else {
            manager.disable()
        };
    }
    if let Some(window) = app.get_webview_window("main") {
        let theme = match next.theme.as_str() {
            "light" => Some(tauri::Theme::Light),
            "dark" => Some(tauri::Theme::Dark),
            _ => None,
        };
        let _ = window.set_theme(theme);
    }
    let view = view_state(&state);
    // 托盘电量相关设置变更后立即唤醒调度器，按新配置刷新一次。
    let tray_changed = [
        "trayBatteryEnabled",
        "trayBatteryRefreshSec",
        "trayLowBatteryThreshold",
        "trayLowBatteryNotify",
    ]
    .iter()
    .any(|key| patch.get(*key).is_some());
    if tray_changed {
        state.tray.request_refresh();
    }
    emit_settings_changed(&app);
    view
}

#[tauri::command]
pub fn settings_open_data_dir(state: State<'_, AppState>) -> OpenDataDirResult {
    let path = state.data_dir.to_string_lossy().to_string();
    let result = open_in_file_manager(&path);
    OpenDataDirResult {
        ok: result.is_ok(),
        error: result.err(),
    }
}

/// 异步保存对话框：等待用户选择保存路径，取消或路径无效时返回 None。
async fn pick_save_path(app: &AppHandle, file_name: String) -> Option<PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(file_name)
        .add_filter("SQLite 数据库", &["db"])
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    match rx.await {
        Ok(Some(file)) => file.into_path().ok(),
        _ => None,
    }
}

/// 异步打开对话框：等待用户选择备份文件，取消或路径无效时返回 None。
async fn pick_backup_path(app: &AppHandle) -> Option<PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("SQLite 数据库", &["db", "sqlite", "sqlite3"])
        .pick_file(move |path| {
            let _ = tx.send(path);
        });
    match rx.await {
        Ok(Some(file)) => file.into_path().ok(),
        _ => None,
    }
}

#[tauri::command]
pub async fn settings_export_backup(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ExportBackupResult, String> {
    let file_name = format!(
        "office-software-backup-{}.db",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    );
    let db = state.db.clone();
    let Some(target) = pick_save_path(&app, file_name).await else {
        return Ok(ExportBackupResult {
            canceled: true,
            file_path: None,
            error: None,
        });
    };

    emit_transfer_progress(&app, OPERATION_EXPORT, "preparing", 0, "正在准备导出数据库");

    let handle = app.clone();
    let task_target = target.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        backup::export_database(&db, &task_target, &mut |item| {
            emit_transfer_progress(
                &handle,
                OPERATION_EXPORT,
                item.stage,
                item.percent,
                item.message,
            );
        })
    })
    .await;

    let outcome = match result {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => {
            let message = error.to_string();
            emit_transfer_progress(&app, OPERATION_EXPORT, "failed", 0, message.clone());
            return Ok(ExportBackupResult {
                canceled: false,
                file_path: None,
                error: Some(message),
            });
        }
        Err(error) => {
            let message = format!("导出失败：后台任务执行出错（{error}）");
            emit_transfer_progress(&app, OPERATION_EXPORT, "failed", 0, message.clone());
            return Ok(ExportBackupResult {
                canceled: false,
                file_path: None,
                error: Some(message),
            });
        }
    };

    emit_transfer_progress(
        &app,
        OPERATION_EXPORT,
        "completed",
        100,
        format!("导出完成（{}）", format_bytes(outcome.bytes)),
    );
    Ok(ExportBackupResult {
        canceled: false,
        file_path: Some(outcome.file_path.to_string_lossy().to_string()),
        error: None,
    })
}

#[tauri::command]
pub async fn settings_import_backup(
    app: AppHandle,
    state: State<'_, AppState>,
    request: serde_json::Value,
) -> Result<ImportBackupResult, String> {
    let strategy = ConflictStrategy::parse(
        request
            .get("strategy")
            .and_then(|value| value.as_str())
            .unwrap_or("merge"),
    );
    let ignored_tables: Vec<String> = backup::IGNORED_IMPORT_TABLES
        .iter()
        .map(|table| table.to_string())
        .collect();
    let db = state.db.clone();
    let data_dir = state.data_dir.clone();
    let settings = state.settings.clone();
    let app_version = state.app_version.clone();

    let Some(source) = pick_backup_path(&app).await else {
        return Ok(ImportBackupResult {
            canceled: true,
            file_path: None,
            backup_path: None,
            strategy: None,
            imported: 0,
            skipped: 0,
            tables: Vec::new(),
            ignored_tables,
            needs_restart: false,
            error: None,
        });
    };
    let source_text = source.to_string_lossy().to_string();
    let backup_dir = data_dir.join("backups");

    let handle = app.clone();
    let task_source = source.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        backup::import_database(&db, &task_source, strategy, &backup_dir, &mut |item| {
            emit_transfer_progress(
                &handle,
                OPERATION_IMPORT,
                item.stage,
                item.percent,
                item.message,
            );
        })
    })
    .await;

    let outcome = match result {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => {
            let message = error.to_string();
            emit_transfer_progress(&app, OPERATION_IMPORT, "failed", 0, message.clone());
            return Ok(ImportBackupResult {
                canceled: false,
                file_path: Some(source_text),
                backup_path: None,
                strategy: Some(strategy.as_str().to_string()),
                imported: 0,
                skipped: 0,
                tables: Vec::new(),
                ignored_tables,
                needs_restart: false,
                error: Some(message),
            });
        }
        Err(error) => {
            let message = format!("导入失败：后台任务执行出错（{error}）");
            emit_transfer_progress(&app, OPERATION_IMPORT, "failed", 0, message.clone());
            return Ok(ImportBackupResult {
                canceled: false,
                file_path: Some(source_text),
                backup_path: None,
                strategy: Some(strategy.as_str().to_string()),
                imported: 0,
                skipped: 0,
                tables: Vec::new(),
                ignored_tables,
                needs_restart: false,
                error: Some(message),
            });
        }
    };

    emit_transfer_progress(&app, OPERATION_IMPORT, "completed", 100, "导入完成");
    let view = SettingsViewState {
        settings: settings.get(),
        app_version,
        data_dir: data_dir.to_string_lossy().to_string(),
        auto_launch_supported: true,
        platform: platform_id(),
    };
    let _ = app.emit("settings:changed", view);

    Ok(ImportBackupResult {
        canceled: false,
        file_path: Some(source_text),
        backup_path: Some(outcome.backup_path.to_string_lossy().to_string()),
        strategy: Some(strategy.as_str().to_string()),
        imported: outcome.imported,
        skipped: outcome.skipped,
        tables: outcome
            .tables
            .iter()
            .map(|item| ImportTableReport {
                table: item.table.clone(),
                imported: item.imported,
                skipped: item.skipped,
            })
            .collect(),
        ignored_tables,
        needs_restart: true,
        error: None,
    })
}

#[tauri::command]
pub fn settings_restart_app(app: AppHandle) {
    app.restart();
}

pub fn open_in_file_manager(path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("explorer");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    command
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub fn reveal_in_file_manager(path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R", path])
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{path}"))
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let parent = std::path::Path::new(path)
            .parent()
            .map(|item| item.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string());
        open_in_file_manager(&parent)
    }
}

pub fn open_with_default(path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("cmd");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(target_os = "windows")]
    command.args(["/C", "start", "", path]);
    #[cfg(not(target_os = "windows"))]
    command.arg(path);
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[allow(dead_code)]
fn _manager_hint(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_data_dir().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_byte_sizes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512.0 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(1024 * 1024 * 3 / 2), "1.5 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0 GB");
    }

    #[test]
    fn transfer_progress_payload_serializes_expected_fields() {
        let payload = TransferProgressPayload {
            operation: OPERATION_IMPORT,
            stage: "importing",
            percent: 42,
            message: "正在导入 notes".to_string(),
        };
        let value = serde_json::to_value(payload).unwrap();
        assert_eq!(value["operation"], "import");
        assert_eq!(value["stage"], "importing");
        assert_eq!(value["percent"], 42);
        assert_eq!(value["message"], "正在导入 notes");
    }

    #[test]
    fn tasks_module_migration_runs_only_once() {
        let store = SettingsStore::new(Arc::new(Db::open_in_memory().unwrap()));
        store
            .db
            .write_setting(
                "app",
                &serde_json::json!({
                    "theme": "dark",
                    "visibleModules": ["alarms", "market"]
                })
                .to_string(),
            )
            .unwrap();

        let migrated = store.get();
        assert!(migrated.visible_modules.iter().any(|id| id == "tasks"));
        assert!(store.db.read_setting(TASKS_MODULE_MIGRATION_KEY).is_some());

        // 用户主动隐藏 tasks 后，迁移不得再次强制显示。
        let hidden = store.update(&serde_json::json!({"visibleModules": ["alarms"]}));
        assert!(!hidden.visible_modules.iter().any(|id| id == "tasks"));
        assert!(!store.get().visible_modules.iter().any(|id| id == "tasks"));
    }

    #[test]
    fn convert_module_migration_runs_only_once() {
        let store = SettingsStore::new(Arc::new(Db::open_in_memory().unwrap()));
        store
            .db
            .write_setting(
                "app",
                &serde_json::json!({
                    "theme": "light",
                    "visibleModules": ["alarms", "files"]
                })
                .to_string(),
            )
            .unwrap();

        // 旧设置缺少 convert 时，一次性补入并写入迁移标记。
        let migrated = store.get();
        assert!(migrated.visible_modules.iter().any(|id| id == "convert"));
        assert!(store
            .db
            .read_setting(CONVERT_MODULE_MIGRATION_KEY)
            .is_some());

        // 用户主动隐藏 convert 后，迁移不得再次强制显示。
        let hidden = store.update(&serde_json::json!({"visibleModules": ["alarms"]}));
        assert!(!hidden.visible_modules.iter().any(|id| id == "convert"));
        assert!(!store.get().visible_modules.iter().any(|id| id == "convert"));
    }

    #[test]
    fn deskmate_module_migration_runs_only_once() {
        let store = SettingsStore::new(Arc::new(Db::open_in_memory().unwrap()));
        store
            .db
            .write_setting(
                "app",
                &serde_json::json!({
                    "theme": "system",
                    "visibleModules": ["alarms", "devices"]
                })
                .to_string(),
            )
            .unwrap();

        // 旧设置缺少 deskmate 时，一次性补入并写入迁移标记。
        let migrated = store.get();
        assert!(migrated.visible_modules.iter().any(|id| id == "deskmate"));
        assert!(store
            .db
            .read_setting(DESKMATE_MODULE_MIGRATION_KEY)
            .is_some());

        // 用户主动隐藏 deskmate 后，迁移不得再次强制显示。
        let hidden = store.update(&serde_json::json!({"visibleModules": ["alarms"]}));
        assert!(!hidden.visible_modules.iter().any(|id| id == "deskmate"));
        assert!(!store
            .get()
            .visible_modules
            .iter()
            .any(|id| id == "deskmate"));
    }
}
