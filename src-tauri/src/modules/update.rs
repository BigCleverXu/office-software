use crate::modules::settings::{open_in_file_manager, open_with_default, reveal_in_file_manager};
use crate::state::AppState;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

const GITHUB_RELEASES: &str =
    "https://api.github.com/repos/BigCleverXu/office-software/releases/latest";
const DOWNLOAD_PREFIX: &str = "/BigCleverXu/office-software/releases/download/";
const RELEASE_PAGE_PREFIX: &str = "https://github.com/BigCleverXu/office-software/releases/";

fn is_allowed_download_url(url: &str) -> bool {
    url.contains(DOWNLOAD_PREFIX)
}

fn is_allowed_release_page(url: &str) -> bool {
    url.starts_with(RELEASE_PAGE_PREFIX)
}

pub struct UpdateService {
    version: String,
    snapshot: Mutex<Value>,
    cancel: Arc<AtomicBool>,
    notified: Mutex<std::collections::HashSet<String>>,
    pending: Mutex<Option<Value>>,
}

fn normalize_version(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).to_string()
}

fn version_parts(value: &str) -> Vec<i64> {
    value
        .split(['.', '-', '+'])
        .map(|part| part.parse::<i64>().unwrap_or(0))
        .collect()
}

fn newer_than(latest: &str, current: &str) -> bool {
    let left = version_parts(latest);
    let right = version_parts(current);
    let length = left.len().max(right.len());
    for index in 0..length {
        let a = *left.get(index).unwrap_or(&0);
        let b = *right.get(index).unwrap_or(&0);
        if a != b {
            return a > b;
        }
    }
    false
}

impl UpdateService {
    pub fn new(version: String) -> Self {
        Self {
            version,
            snapshot: Mutex::new(json!({ "status": "idle" })),
            cancel: Arc::new(AtomicBool::new(false)),
            notified: Mutex::new(std::collections::HashSet::new()),
            pending: Mutex::new(None),
        }
    }

    pub async fn check(&self) -> Value {
        let client = match reqwest::Client::builder()
            .user_agent("reminder-app")
            .timeout(std::time::Duration::from_secs(5))
            .build()
        {
            Ok(client) => client,
            Err(_) => {
                return json!({
                    "status": "error", "currentVersion": self.version, "reason": "unknown"
                })
            }
        };
        let response = match client.get(GITHUB_RELEASES).send().await {
            Ok(response) => response,
            Err(error) => {
                let reason = if error.is_timeout() {
                    "timeout"
                } else {
                    "network"
                };
                return json!({
                    "status": "error", "currentVersion": self.version, "reason": reason
                });
            }
        };
        if response.status() == 404 {
            return json!({ "status": "no-release", "currentVersion": self.version });
        }
        if response.status() == 429 || response.status() == 403 {
            return json!({
                "status": "error", "currentVersion": self.version, "reason": "rate-limited"
            });
        }
        if !response.status().is_success() {
            return json!({
                "status": "error", "currentVersion": self.version, "reason": "network"
            });
        }
        let Ok(payload) = response.json::<Value>().await else {
            return json!({
                "status": "error", "currentVersion": self.version, "reason": "unreadable"
            });
        };
        let tag = payload
            .get("tag_name")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let latest = normalize_version(&tag);
        if latest.is_empty() {
            return json!({
                "status": "error", "currentVersion": self.version, "reason": "unreadable"
            });
        }
        let assets = payload
            .get("assets")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let name = item.get("name")?.as_str()?.to_string();
                        let url = item.get("browser_download_url")?.as_str()?.to_string();
                        if !url.contains(DOWNLOAD_PREFIX) {
                            return None;
                        }
                        Some(json!({
                            "name": name,
                            "size": item.get("size").and_then(|value| value.as_i64()).unwrap_or(0),
                            "downloadUrl": url
                        }))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let release = json!({
            "version": latest,
            "tag": tag,
            "title": payload.get("name").and_then(|value| value.as_str()).unwrap_or(&tag),
            "notes": payload.get("body").and_then(|value| value.as_str()).unwrap_or(""),
            "publishedAt": payload.get("published_at").and_then(|value| value.as_str()),
            "pageUrl": payload.get("html_url").and_then(|value| value.as_str()).unwrap_or(""),
            "assets": assets
        });
        if newer_than(&latest, &self.version) {
            json!({
                "status": "update-available",
                "currentVersion": self.version,
                "release": release
            })
        } else {
            json!({
                "status": "up-to-date",
                "currentVersion": self.version,
                "release": release
            })
        }
    }

    pub fn deliver(&self, app: &AppHandle, result: Value) {
        if result.get("status").and_then(|value| value.as_str()) != Some("update-available") {
            return;
        }
        let version = result
            .get("release")
            .and_then(|value| value.get("version"))
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        if version.is_empty() {
            return;
        }
        if !self.notified.lock().insert(version) {
            return;
        }
        let visible = app
            .get_webview_window("main")
            .map(|window| {
                window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
            })
            .unwrap_or(false);
        if !visible {
            *self.pending.lock() = Some(result);
            return;
        }
        let _ = app.emit("update:available", result);
    }

    pub fn flush_pending(&self, app: &AppHandle) {
        let Some(pending) = self.pending.lock().take() else {
            return;
        };
        let visible = app
            .get_webview_window("main")
            .map(|window| {
                window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
            })
            .unwrap_or(false);
        if visible {
            let _ = app.emit("update:available", pending);
        } else {
            *self.pending.lock() = Some(pending);
        }
    }

    pub fn snapshot(&self) -> Value {
        self.snapshot.lock().clone()
    }

    /// 统一写入失败快照并返回失败终态，避免各处重复拼装
    fn fail(&self, asset: &Value, reason: &str, detail: Option<String>) -> Value {
        let mut snapshot = json!({
            "status": "failed",
            "asset": asset,
            "reason": reason
        });
        if let Some(detail) = detail.clone() {
            snapshot["detail"] = json!(detail);
        }
        *self.snapshot.lock() = snapshot;
        let mut result = json!({ "status": "failed", "reason": reason });
        if let Some(detail) = detail {
            result["detail"] = json!(detail);
        }
        result
    }

    /// 执行完整下载并返回终态（completed / cancelled / failed）
    async fn download(self: Arc<Self>, app: AppHandle, asset: Value) -> Value {
        let name = asset
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or("update")
            .to_string();
        let url = asset
            .get("downloadUrl")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        if !is_allowed_download_url(&url) {
            return self.fail(
                &asset,
                "invalid-asset",
                Some("下载地址不在允许范围".to_string()),
            );
        }
        if self
            .snapshot
            .lock()
            .get("status")
            .and_then(|value| value.as_str())
            == Some("downloading")
        {
            return json!({ "status": "failed", "reason": "busy" });
        }
        self.cancel.store(false, Ordering::SeqCst);
        let asset_size = asset
            .get("size")
            .and_then(|value| value.as_i64())
            .unwrap_or(0)
            .max(0) as u64;
        let dir = app
            .path()
            .temp_dir()
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("reminder-app-updates");
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join(&name);
        *self.snapshot.lock() = json!({
            "status": "downloading",
            "asset": asset,
            "progress": {
                "fileName": name,
                "transferred": 0,
                "total": asset_size,
                "percent": 0
            }
        });
        let client = match reqwest::Client::builder()
            .user_agent("reminder-app")
            .timeout(std::time::Duration::from_secs(60))
            .build()
        {
            Ok(client) => client,
            Err(_) => return self.fail(&asset, "unknown", None),
        };
        let response = match client.get(&url).send().await {
            Ok(response) => response,
            Err(error) => {
                let reason = if error.is_timeout() {
                    "timeout"
                } else {
                    "network"
                };
                return self.fail(&asset, reason, None);
            }
        };
        if !response.status().is_success() {
            let detail = format!("HTTP {}", response.status());
            return self.fail(&asset, "http", Some(detail));
        }
        let total = response.content_length().unwrap_or(asset_size);
        let mut file = match std::fs::File::create(&file_path) {
            Ok(file) => file,
            Err(_) => return self.fail(&asset, "write", None),
        };
        let mut transferred = 0u64;
        let mut last_percent: i64 = 0;
        let mut last_emit = std::time::Instant::now();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if self.cancel.load(Ordering::SeqCst) {
                drop(file);
                let _ = std::fs::remove_file(&file_path);
                *self.snapshot.lock() = json!({ "status": "idle" });
                return json!({ "status": "cancelled" });
            }
            let Ok(chunk) = chunk else {
                return self.fail(&asset, "network", None);
            };
            if file.write_all(&chunk).is_err() {
                return self.fail(&asset, "write", None);
            }
            transferred += chunk.len() as u64;
            let percent = if total > 0 {
                (((transferred as f64 / total as f64) * 100.0).round() as i64).clamp(0, 100)
            } else {
                0
            };
            let progress = json!({
                "fileName": name,
                "transferred": transferred,
                "total": total,
                "percent": percent
            });
            *self.snapshot.lock() = json!({
                "status": "downloading",
                "asset": asset,
                "progress": progress
            });
            let now = std::time::Instant::now();
            if percent != last_percent
                || now.duration_since(last_emit) >= std::time::Duration::from_millis(100)
            {
                let _ = app.emit("update:download-progress", &progress);
                last_percent = percent;
                last_emit = now;
            }
        }
        drop(file);
        if total > 0 {
            let final_progress = json!({
                "fileName": name,
                "transferred": total,
                "total": total,
                "percent": 100
            });
            let _ = app.emit("update:download-progress", &final_progress);
        }
        *self.snapshot.lock() = json!({
            "status": "completed",
            "asset": asset,
            "fileName": name,
            "filePath": file_path.to_string_lossy()
        });
        json!({
            "status": "completed",
            "fileName": name,
            "filePath": file_path.to_string_lossy()
        })
    }
}

pub fn start_auto_check(app: AppHandle, service: Arc<UpdateService>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        loop {
            let result = service.check().await;
            service.deliver(&app, result);
            tokio::time::sleep(std::time::Duration::from_secs(4 * 60 * 60)).await;
        }
    });
}

#[tauri::command]
pub async fn update_check(state: State<'_, AppState>) -> Result<Value, String> {
    Ok(state.update.check().await)
}

#[tauri::command]
pub async fn update_download(
    app: AppHandle,
    state: State<'_, AppState>,
    asset: Value,
) -> Result<Value, String> {
    Ok(state.update.clone().download(app, asset).await)
}

#[tauri::command]
pub fn update_download_state(state: State<'_, AppState>) -> Value {
    state.update.snapshot()
}

#[tauri::command]
pub fn update_cancel_download(state: State<'_, AppState>) {
    state.update.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn update_open_downloaded(state: State<'_, AppState>, file_path: String) -> Value {
    let _ = &state;
    if !std::path::Path::new(&file_path).exists() {
        return json!({ "status": "failed" });
    }
    match open_with_default(&file_path) {
        Ok(()) => json!({ "status": "opened" }),
        Err(_) => json!({ "status": "failed" }),
    }
}

#[tauri::command]
pub fn update_show_in_folder(file_path: String) -> Result<(), String> {
    reveal_in_file_manager(&file_path)
}

#[tauri::command]
pub fn update_open_release_page(app: AppHandle, url: String) -> Result<(), String> {
    if !is_allowed_release_page(&url) {
        return Err("发行版页面地址无效".to_string());
    }
    tauri_plugin_opener::OpenerExt::opener(&app)
        .open_url(url, None::<String>)
        .map_err(|error| format!("打开浏览器失败：{error}"))
}

#[allow(dead_code)]
fn _open_dir(path: &str) {
    let _ = open_in_file_manager(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        assert!(newer_than("2.11.7", "2.11.6"));
        assert!(newer_than("2.12.0", "2.11.9"));
        assert!(!newer_than("2.11.6", "2.11.6"));
        assert!(!newer_than("2.11.5", "2.11.6"));
        assert!(newer_than("3.0.0", "2.99.99"));
        assert_eq!(normalize_version("v2.11.6"), "2.11.6");
    }

    #[test]
    fn allowed_download_url() {
        assert!(is_allowed_download_url(
            "https://github.com/BigCleverXu/office-software/releases/download/v3.0.2/app.dmg"
        ));
        assert!(!is_allowed_download_url(
            "https://example.com/releases/download/v3.0.2/app.dmg"
        ));
        assert!(!is_allowed_download_url("https://example.com/app.dmg"));
    }

    #[test]
    fn allowed_release_page() {
        assert!(is_allowed_release_page(
            "https://github.com/BigCleverXu/office-software/releases/tag/v3.0.2"
        ));
        assert!(!is_allowed_release_page(
            "https://github.com/OtherOwner/office-software/releases/tag/v3.0.2"
        ));
        assert!(!is_allowed_release_page(
            "https://example.com/BigCleverXu/office-software/releases/tag/v3.0.2"
        ));
    }
}
