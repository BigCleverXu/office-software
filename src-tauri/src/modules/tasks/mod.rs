//! 任务模块：进程 + 性能的进程内 MVP。
//!
//! 快照常驻内存，刷新走 `spawn_blocking`，单飞保护避免并发重复采样。
//! 本期不持久化历史、不启动后台调度，由前端按可见性轮询。

pub mod icons;
pub mod model;
pub mod processes;
pub mod system;

pub use model::*;

use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, State};

use crate::models::{local_clock_seconds, now_ms};
use crate::state::AppState;

use system::SystemSampler;

pub const TASK_WARNING_UNSUPPORTED: &str = "当前平台暂不支持任务管理";

fn is_supported_platform(platform: &str) -> bool {
    matches!(platform, "darwin" | "win32")
}

fn loading_snapshot(platform: &str) -> TaskSnapshot {
    let supported = is_supported_platform(platform);
    TaskSnapshot {
        platform: platform.to_string(),
        supported,
        status: if supported { "loading" } else { "partial" }.to_string(),
        warnings: if supported {
            Vec::new()
        } else {
            vec![TASK_WARNING_UNSUPPORTED.to_string()]
        },
        ..TaskSnapshot::default()
    }
}

fn unsupported_snapshot(platform: &str, now: i64) -> TaskSnapshot {
    TaskSnapshot {
        platform: platform.to_string(),
        supported: false,
        status: "partial".to_string(),
        warnings: vec![TASK_WARNING_UNSUPPORTED.to_string()],
        updated_at: Some(now),
        updated_at_label: local_clock_seconds(now),
        ..TaskSnapshot::default()
    }
}

/// 分段状态：仅在采集过对应分段后参与状态汇总。
#[derive(Debug, Clone, Default)]
struct StatusState {
    attempted: bool,
    metrics_ok: bool,
    processes_ok: bool,
    metrics_warnings: Vec<String>,
    process_warnings: Vec<String>,
}

/// 全部成功 → `ready`；全部失败 → `failed`；其余（含未采集）→ `partial`。
fn status_of(state: &StatusState) -> &'static str {
    if !state.attempted {
        return "loading";
    }
    if state.metrics_ok && state.processes_ok {
        "ready"
    } else if !state.metrics_ok && !state.processes_ok {
        "failed"
    } else {
        "partial"
    }
}

/// 去除空串、首尾空白与重复告警，保留首次出现顺序。
fn normalize_warnings(warnings: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    warnings
        .into_iter()
        .map(|warning| warning.trim().to_string())
        .filter(|warning| !warning.is_empty() && seen.insert(warning.clone()))
        .collect()
}

/// 刷新并发保护：离开作用域（含 panic）时释放。
struct RefreshGuard<'a> {
    refreshing: &'a AtomicBool,
}

impl Drop for RefreshGuard<'_> {
    fn drop(&mut self) {
        self.refreshing.store(false, Ordering::Release);
    }
}

pub struct TaskService {
    snapshot: Mutex<TaskSnapshot>,
    status: Mutex<StatusState>,
    sampler: Mutex<Option<SystemSampler>>,
    refreshing: AtomicBool,
}

impl Default for TaskService {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskService {
    pub fn new() -> Self {
        let platform = crate::state::platform_id();
        Self {
            snapshot: Mutex::new(loading_snapshot(&platform)),
            status: Mutex::new(StatusState::default()),
            sampler: Mutex::new(None),
            refreshing: AtomicBool::new(false),
        }
    }

    pub fn state(&self) -> TaskState {
        TaskState {
            snapshot: self.snapshot.lock().clone(),
        }
    }

    /// 尝试取得刷新权；已有刷新进行中时返回 `None`。
    fn try_begin_refresh(&self) -> Option<RefreshGuard<'_>> {
        self.refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then(|| RefreshGuard {
                refreshing: &self.refreshing,
            })
    }

    pub fn refresh(&self, scope: TaskRefreshScope) -> TaskSnapshot {
        // 并发/重复刷新：直接返回当前快照，不叠加采集。
        let Some(_guard) = self.try_begin_refresh() else {
            return self.snapshot.lock().clone();
        };

        let platform = crate::state::platform_id();
        let now = now_ms();
        if !is_supported_platform(&platform) {
            let unsupported = unsupported_snapshot(&platform, now);
            *self.status.lock() = StatusState::default();
            *self.snapshot.lock() = unsupported.clone();
            return unsupported;
        }

        let collection = {
            let mut sampler = self.sampler.lock();
            let sampler = sampler.get_or_insert_with(SystemSampler::new);
            sampler.collect(scope, now)
        };

        let mut status = self.status.lock();
        status.attempted = true;
        if scope.includes_metrics() {
            status.metrics_ok = collection.metrics.is_some();
            status.metrics_warnings = collection.metrics_warnings;
        }
        if scope.includes_processes() {
            status.processes_ok = collection.processes.is_some();
            status.process_warnings = collection.process_warnings;
        }
        let next_status = status_of(&status).to_string();
        let mut warnings = status.metrics_warnings.clone();
        warnings.extend(status.process_warnings.clone());
        let warnings = normalize_warnings(warnings);
        drop(status);

        let mut snapshot = self.snapshot.lock();
        snapshot.platform = platform;
        snapshot.supported = true;
        if let Some(metrics) = collection.metrics {
            snapshot.metrics = Some(metrics);
        }
        if let Some(processes) = collection.processes {
            snapshot.process_count = processes.len() as i64;
            snapshot.processes = processes;
        }
        snapshot.status = next_status;
        snapshot.warnings = warnings;
        snapshot.updated_at = Some(now);
        snapshot.updated_at_label = local_clock_seconds(now);
        snapshot.clone()
    }

    /// 结束单个进程或进程树；操作后刷新进程分段并返回最新快照。
    pub fn kill_process(&self, pid: u32, start_time: u64, tree: bool) -> TaskActionResult {
        let platform = crate::state::platform_id();
        if !is_supported_platform(&platform) {
            return TaskActionResult {
                ok: false,
                error: Some(TASK_WARNING_UNSUPPORTED.to_string()),
                snapshot: self.snapshot.lock().clone(),
            };
        }

        let outcome = {
            let mut sampler = self.sampler.lock();
            let sampler = sampler.get_or_insert_with(SystemSampler::new);
            sampler.kill(pid, start_time, tree)
        };
        let snapshot = self.refresh(TaskRefreshScope::Processes);
        match outcome {
            Ok(()) => TaskActionResult {
                ok: true,
                error: None,
                snapshot,
            },
            Err(error) => TaskActionResult {
                ok: false,
                error: Some(error),
                snapshot,
            },
        }
    }
}

#[tauri::command]
pub fn tasks_get_state(state: State<'_, AppState>) -> TaskState {
    state.tasks.state()
}

/// 在系统文件管理器中定位进程可执行文件。
///
/// 不复用文件搜索模块的 `files_reveal`，因为后者只允许索引根目录内的路径。
#[tauri::command]
pub fn tasks_reveal_path(path: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("文件路径无效".to_string());
    }
    crate::modules::settings::reveal_in_file_manager(&path)
}

#[tauri::command]
pub async fn tasks_refresh(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: Option<String>,
) -> Result<TaskState, String> {
    let scope = TaskRefreshScope::parse(scope.as_deref());
    let service = state.tasks.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || service.refresh(scope))
        .await
        .map_err(|error| error.to_string())?;
    let task_state = TaskState {
        snapshot: snapshot.clone(),
    };
    let _ = app.emit("tasks:state-changed", task_state.clone());
    Ok(task_state)
}

#[tauri::command]
pub async fn tasks_kill_process(
    app: AppHandle,
    state: State<'_, AppState>,
    pid: u32,
    start_time: u64,
) -> Result<TaskActionResult, String> {
    let service = state.tasks.clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || service.kill_process(pid, start_time, false))
            .await
            .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "tasks:state-changed",
        TaskState {
            snapshot: result.snapshot.clone(),
        },
    );
    Ok(result)
}

#[tauri::command]
pub async fn tasks_kill_process_tree(
    app: AppHandle,
    state: State<'_, AppState>,
    pid: u32,
    start_time: u64,
) -> Result<TaskActionResult, String> {
    let service = state.tasks.clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || service.kill_process(pid, start_time, true))
            .await
            .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "tasks:state-changed",
        TaskState {
            snapshot: result.snapshot.clone(),
        },
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(metrics_ok: bool, processes_ok: bool) -> StatusState {
        StatusState {
            attempted: true,
            metrics_ok,
            processes_ok,
            ..StatusState::default()
        }
    }

    #[test]
    fn status_summary() {
        assert_eq!(status_of(&StatusState::default()), "loading");
        assert_eq!(status_of(&status(true, true)), "ready");
        assert_eq!(status_of(&status(true, false)), "partial");
        assert_eq!(status_of(&status(false, true)), "partial");
        assert_eq!(status_of(&status(false, false)), "failed");
    }

    #[cfg(unix)]
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn kills_a_spawned_test_process() {
        use std::process::Command;

        let mut child = Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("应能启动测试进程");
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(300));

        let service = TaskService::new();
        let snapshot = service.refresh(TaskRefreshScope::All);
        let process = snapshot
            .processes
            .iter()
            .find(|process| process.pid == pid)
            .expect("测试进程应出现在快照中");

        let result = service.kill_process(pid, process.start_time, false);
        assert!(result.ok, "结束测试进程应成功：{:?}", result.error);
        let _ = child.wait();
    }

    #[test]
    fn warnings_are_trimmed_and_deduplicated() {
        let warnings = normalize_warnings(vec![
            "GPU 信息不可用".to_string(),
            " 用户信息不可用 ".to_string(),
            "GPU 信息不可用".to_string(),
            "   ".to_string(),
        ]);
        assert_eq!(
            warnings,
            vec!["GPU 信息不可用".to_string(), "用户信息不可用".to_string()]
        );
    }

    #[test]
    fn unsupported_snapshot_is_marked_partial() {
        assert!(is_supported_platform("darwin"));
        assert!(is_supported_platform("win32"));
        assert!(!is_supported_platform("linux"));

        let snapshot = unsupported_snapshot("linux", 1_700_000_000_000);
        assert!(!snapshot.supported);
        assert_eq!(snapshot.status, "partial");
        assert_eq!(
            snapshot.warnings,
            vec![TASK_WARNING_UNSUPPORTED.to_string()]
        );
        assert!(snapshot.metrics.is_none());
        assert!(snapshot.processes.is_empty());
        assert_eq!(snapshot.updated_at, Some(1_700_000_000_000));
    }

    #[test]
    fn refresh_guard_is_single_flight() {
        let service = TaskService::new();
        let guard = service.try_begin_refresh().expect("first refresh acquires");
        assert!(service.try_begin_refresh().is_none());
        drop(guard);
        assert!(service.try_begin_refresh().is_some());
    }
}
