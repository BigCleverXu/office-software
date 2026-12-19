//! 任务 / 设备采集模块的公共工具：平台判断、告警归一化与刷新并发保护。

use std::sync::atomic::{AtomicBool, Ordering};

/// 当前仅支持 macOS（darwin）与 Windows（win32）。
pub(crate) fn is_supported_platform(platform: &str) -> bool {
    matches!(platform, "darwin" | "win32")
}

/// 去除空串、首尾空白与重复告警，保留首次出现顺序。
pub(crate) fn normalize_warnings(warnings: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    warnings
        .into_iter()
        .map(|warning| warning.trim().to_string())
        .filter(|warning| !warning.is_empty() && seen.insert(warning.clone()))
        .collect()
}

/// 刷新并发保护：离开作用域（含 panic）时释放。
pub(crate) struct RefreshGuard<'a> {
    refreshing: &'a AtomicBool,
}

impl Drop for RefreshGuard<'_> {
    fn drop(&mut self) {
        self.refreshing.store(false, Ordering::Release);
    }
}

impl<'a> RefreshGuard<'a> {
    /// 尝试取得刷新权；已有刷新进行中时返回 `None`。
    pub(crate) fn acquire(refreshing: &'a AtomicBool) -> Option<Self> {
        refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| Self { refreshing })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_support_matches_desktop_targets() {
        assert!(is_supported_platform("darwin"));
        assert!(is_supported_platform("win32"));
        assert!(!is_supported_platform("linux"));
        assert!(!is_supported_platform(""));
    }

    #[test]
    fn warnings_are_trimmed_deduplicated_and_ordered() {
        let warnings = normalize_warnings(vec![
            "  第一  ".to_string(),
            String::new(),
            "第二".to_string(),
            "第一".to_string(),
            "   ".to_string(),
        ]);
        assert_eq!(warnings, vec!["第一".to_string(), "第二".to_string()]);
    }

    #[test]
    fn refresh_guard_releases_on_drop() {
        let refreshing = AtomicBool::new(false);
        let guard = RefreshGuard::acquire(&refreshing).expect("首次获取刷新权");
        assert!(refreshing.load(std::sync::atomic::Ordering::Acquire));
        assert!(RefreshGuard::acquire(&refreshing).is_none());

        drop(guard);
        assert!(!refreshing.load(std::sync::atomic::Ordering::Acquire));
        assert!(RefreshGuard::acquire(&refreshing).is_some());
    }
}
