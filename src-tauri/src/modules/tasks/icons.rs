//! 应用图标查询：按进程名与可执行文件路径提取 PNG data URL。
//!
//! 图标提取封装在 `rightkit-app-icon` 中：macOS 使用 NSWorkspace，Windows 使用
//! shell 图标，带内存与磁盘缓存。这里只负责批量接口、缓存实例与 Tauri 命令。

use std::path::PathBuf;
use std::sync::OnceLock;

use rightkit_app_icon::{AppIcons, IconConfig};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

/// 前端请求一个应用图标的输入。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppIconRequest {
    pub key: String,
    pub name: String,
    pub exe: Option<String>,
}

/// 单个应用的图标结果；`icon` 为 `data:image/png;base64,...` 或 `None`。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppIconResult {
    pub key: String,
    pub icon: Option<String>,
}

static ICONS: OnceLock<AppIcons> = OnceLock::new();

/// 单例图标服务；首次调用时按缓存目录初始化，失败则退回纯内存缓存。
fn icons(cache_dir: Option<PathBuf>) -> &'static AppIcons {
    ICONS.get_or_init(|| {
        let mut config = IconConfig::new(cache_dir);
        // 表格行显示约 16px，48px 足够清晰且能控制 data URL 体积。
        config.max_edge = 48;
        config.max_memory_entries = 512;
        AppIcons::new(config)
    })
}

/// 按请求顺序解析图标，便于用纯函数做单元测试。
fn resolve_with<F>(requests: Vec<AppIconRequest>, mut resolver: F) -> Vec<AppIconResult>
where
    F: FnMut(&str, Option<&str>) -> Option<String>,
{
    requests
        .into_iter()
        .map(|request| AppIconResult {
            icon: resolver(&request.name, request.exe.as_deref()),
            key: request.key,
        })
        .collect()
}

fn resolve(cache_dir: Option<PathBuf>, requests: Vec<AppIconRequest>) -> Vec<AppIconResult> {
    let icons = icons(cache_dir);
    resolve_with(requests, |name, exe| {
        let path = icon_path(exe)?;
        icons.data_url(name, Some(&path))
    })
}

/// macOS 的 NSWorkspace 需要 `.app` 应用包路径；进程给的是包内可执行文件路径。
///
/// 非 `.app` 的系统/命令行进程没有可展示的应用图标，返回 `None` 让前端回退
/// 到通用 Activity 图标，避免展示通用的黑色应用占位图。
fn icon_path(exe: Option<&str>) -> Option<String> {
    let exe = exe?.trim();
    if exe.is_empty() {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let path = std::path::Path::new(exe);
        path.ancestors()
            .find(|ancestor| {
                ancestor
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
            })
            .map(|bundle| bundle.to_string_lossy().into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(exe.to_string())
    }
}

/// 批量查询应用图标；单个失败只返回 `None`，不影响其他项。
#[tauri::command]
pub async fn tasks_get_app_icons(
    app: AppHandle,
    requests: Vec<AppIconRequest>,
) -> Vec<AppIconResult> {
    if requests.is_empty() {
        return Vec::new();
    }

    let cache_dir = app
        .path()
        .app_cache_dir()
        .ok()
        .map(|dir| dir.join("app-icons"))
        .filter(|dir| std::fs::create_dir_all(dir).is_ok());

    tauri::async_runtime::spawn_blocking(move || resolve(cache_dir, requests))
        .await
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(key: &str, name: &str, exe: Option<&str>) -> AppIconRequest {
        AppIconRequest {
            key: key.to_string(),
            name: name.to_string(),
            exe: exe.map(str::to_string),
        }
    }

    #[test]
    fn resolves_in_request_order_and_keeps_missing_icons() {
        let results = resolve_with(
            vec![
                request("a", "WeChat", Some("/Applications/WeChat.app")),
                request("b", "unknown", None),
                request("c", "Razer", Some("C:\\Razer\\Razer.exe")),
            ],
            |name, exe| {
                if name == "unknown" {
                    None
                } else {
                    Some(format!("icon:{name}:{exe:?}"))
                }
            },
        );

        assert_eq!(results.len(), 3);
        assert_eq!(results[0].key, "a");
        assert_eq!(
            results[0].icon.as_deref(),
            Some("icon:WeChat:Some(\"/Applications/WeChat.app\")")
        );
        assert_eq!(results[1].key, "b");
        assert_eq!(results[1].icon, None);
        assert_eq!(results[2].key, "c");
        assert_eq!(
            results[2].icon.as_deref(),
            Some("icon:Razer:Some(\"C:\\\\Razer\\\\Razer.exe\")")
        );
    }

    #[test]
    fn empty_requests_return_empty_results() {
        assert!(resolve_with(Vec::new(), |_, _| Some("x".to_string())).is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn resolves_app_bundle_from_executable() {
        assert_eq!(
            icon_path(Some("/Applications/WeChat.app/Contents/MacOS/WeChat")).as_deref(),
            Some("/Applications/WeChat.app")
        );
        assert_eq!(icon_path(Some("/usr/libexec/bird")).as_deref(), None);
        assert_eq!(icon_path(None), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bundle_icon_differs_from_generic_executable_icon() {
        let app = "/Applications/WeChat.app";
        let exe = "/Applications/WeChat.app/Contents/MacOS/WeChat";
        if !std::path::Path::new(exe).exists() {
            return;
        }
        let mut config = IconConfig::new(None);
        config.max_edge = 48;
        let icons = AppIcons::new(config);
        let exe_icon = icons.png("WeChat", Some(exe));
        let bundle_icon = icons.png("WeChat", Some(app));
        assert!(bundle_icon.is_some(), "应用包应返回真实图标");
        assert_ne!(bundle_icon, exe_icon, "应用包图标应与 exe 通用占位图标不同");
    }
}
