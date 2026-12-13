//! 同桌模块的 Tauri 命令。
//!
//! 所有可能阻塞的操作（端口绑定、线程启停、抓屏预览）都放到阻塞线程池，
//! 命令本身只做参数校验与状态返回；状态变化通过 `deskmate:state-changed` 广播。

use tauri::State;

use crate::state::AppState;

use super::capture;
use super::model::{DeskMateSource, DeskMateSources, DeskMateState};

/// 未指定预览宽度时的默认缩略图宽度。
const DEFAULT_PREVIEW_WIDTH: u32 = 480;
/// 预览宽度下限 / 上限。
const MIN_PREVIEW_WIDTH: u32 = 64;
const MAX_PREVIEW_WIDTH: u32 = 1920;

/// 在阻塞线程池执行，避免占用异步运行时线程。
async fn in_background<T, F>(task: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|error| format!("操作失败：{error}"))?
}

#[tauri::command]
pub async fn deskmate_get_state(state: State<'_, AppState>) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || Ok(service.snapshot())).await
}

#[tauri::command]
pub async fn deskmate_list_sources() -> Result<DeskMateSources, String> {
    in_background(capture::list_sources).await
}

#[tauri::command]
pub async fn deskmate_preview_source(
    source: DeskMateSource,
    max_width: Option<u32>,
) -> Result<String, String> {
    let width = max_width
        .unwrap_or(DEFAULT_PREVIEW_WIDTH)
        .clamp(MIN_PREVIEW_WIDTH, MAX_PREVIEW_WIDTH);
    in_background(move || capture::preview_source(&source, width)).await
}

#[tauri::command]
pub async fn deskmate_prepare(state: State<'_, AppState>) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.prepare()?;
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_start(
    state: State<'_, AppState>,
    source: DeskMateSource,
    quality: Option<String>,
) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.start(source, quality)?;
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_stop(state: State<'_, AppState>) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.stop();
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_close_server(state: State<'_, AppState>) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.close_server();
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_set_quality(
    state: State<'_, AppState>,
    quality: String,
) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.set_quality(&quality);
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_refresh_pairing(state: State<'_, AppState>) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.refresh_pairing();
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_disconnect_viewer(
    state: State<'_, AppState>,
    id: String,
) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.disconnect_viewer(&id);
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_remove_paired_device(
    state: State<'_, AppState>,
    id: String,
) -> Result<DeskMateState, String> {
    let service = state.deskmate.clone();
    in_background(move || {
        service.remove_paired_device(&id);
        Ok(service.snapshot())
    })
    .await
}

#[tauri::command]
pub async fn deskmate_open_permission_settings(
    state: State<'_, AppState>,
    kind: String,
) -> Result<(), String> {
    let service = state.deskmate.clone();
    in_background(move || service.open_permission_settings(&kind)).await
}
