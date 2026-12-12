//! 转换模块的 Tauri 命令。
//!
//! 命令参数用 snake_case，前端以 camelCase 调用（Tauri 会自动转换）。

use super::format::FORMATS;
use super::installer;
use super::service::{
    ConvertJob, ConvertSettings, ConvertState, ConvertTargetCheck, EngineCatalogEntry,
};
use crate::modules::settings::{open_with_default, reveal_in_file_manager};
use crate::state::AppState;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

/// 全部已知格式的扩展名，用于文件选择器过滤。
fn all_extensions() -> Vec<&'static str> {
    FORMATS
        .iter()
        .flat_map(|def| def.extensions.iter().copied())
        .collect()
}

#[tauri::command]
pub async fn convert_get_state(state: State<'_, AppState>) -> Result<ConvertState, String> {
    let service = state.convert.clone();
    tauri::async_runtime::spawn_blocking(move || service.state())
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn convert_detect_engines(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ConvertState, String> {
    let view = state.convert.detect_engines();
    state.convert.emit_state(&app);
    Ok(view)
}

#[tauri::command]
pub async fn convert_pick_files(app: AppHandle) -> Result<Vec<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let extensions = all_extensions();
    app.dialog()
        .file()
        .add_filter("所有支持的文件", &extensions)
        .pick_files(move |paths| {
            let _ = tx.send(paths);
        });
    match rx.await {
        Ok(Some(paths)) => Ok(paths
            .into_iter()
            .filter_map(|path| path.into_path().ok())
            .map(|path| path.to_string_lossy().to_string())
            .collect()),
        _ => Ok(Vec::new()),
    }
}

#[tauri::command]
pub async fn convert_pick_output_dir(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |path| {
        let _ = tx.send(path);
    });
    match rx.await {
        Ok(Some(dir)) => dir
            .into_path()
            .map(|path| Some(path.to_string_lossy().to_string()))
            .map_err(|error| format!("输出目录无效：{error}")),
        _ => Ok(None),
    }
}

#[tauri::command]
pub fn convert_enqueue(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
    target_format: String,
) -> Result<ConvertJob, String> {
    state.convert.enqueue(&app, paths, target_format)
}

#[tauri::command]
pub fn convert_cancel_item(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    item_id: String,
) -> Result<(), String> {
    state.convert.cancel_item(&app, &job_id, &item_id)
}

#[tauri::command]
pub fn convert_clear_finished(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ConvertState, String> {
    state.convert.clear_finished();
    state.convert.emit_state(&app);
    Ok(state.convert.state())
}

#[tauri::command]
pub fn convert_open_output(_state: State<'_, AppState>, path: String) -> Result<(), String> {
    open_with_default(&path)
}

#[tauri::command]
pub fn convert_reveal_output(_state: State<'_, AppState>, path: String) -> Result<(), String> {
    reveal_in_file_manager(&path)
}

#[tauri::command]
pub fn convert_update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: serde_json::Value,
) -> Result<ConvertSettings, String> {
    let settings = state.convert.update_settings(&patch)?;
    state.convert.emit_state(&app);
    Ok(settings)
}

#[tauri::command]
pub fn convert_engine_catalog(
    state: State<'_, AppState>,
) -> Result<Vec<EngineCatalogEntry>, String> {
    Ok(state.convert.engine_catalog())
}

/// 启动后台安装；进度与状态通过事件推送，命令立即返回。
#[tauri::command]
pub async fn convert_engine_install(
    app: AppHandle,
    state: State<'_, AppState>,
    engine_id: String,
) -> Result<(), String> {
    state.convert.start_engine_install(&app, &engine_id)
}

#[tauri::command]
pub fn convert_engine_cancel_install(
    state: State<'_, AppState>,
    engine_id: String,
) -> Result<(), String> {
    state.convert.cancel_engine_install(&engine_id)
}

#[tauri::command]
pub fn convert_engine_uninstall(
    app: AppHandle,
    state: State<'_, AppState>,
    engine_id: String,
) -> Result<(), String> {
    state.convert.uninstall_engine(&engine_id)?;
    state.convert.emit_state(&app);
    Ok(())
}

/// 在系统浏览器中打开引擎的官方页面；仅允许 https 地址。
#[tauri::command]
pub fn convert_open_engine_source(
    app: AppHandle,
    state: State<'_, AppState>,
    engine_id: String,
) -> Result<(), String> {
    let from_package = installer::packages_for(&engine_id)
        .first()
        .map(|package| package.source_url.to_string());
    let from_catalog = state
        .convert
        .engine_catalog()
        .into_iter()
        .find(|entry| entry.id == engine_id)
        .and_then(|entry| entry.source_url);
    let url = from_package
        .or(from_catalog)
        .ok_or_else(|| "该引擎没有可用的官方页面".to_string())?;
    if !url.starts_with("https://") {
        return Err("引擎官方页面地址无效".to_string());
    }
    tauri_plugin_opener::OpenerExt::opener(&app)
        .open_url(url, None::<String>)
        .map_err(|error| format!("打开浏览器失败：{error}"))
}

#[tauri::command]
pub fn convert_check_targets(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<ConvertTargetCheck>, String> {
    Ok(state.convert.check_targets(&paths))
}
