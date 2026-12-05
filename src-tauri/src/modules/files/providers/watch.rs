//! 文件事件监听：统一使用 notify（Windows ReadDirectoryChangesW /
//! macOS FSEvents / Linux inotify），500ms 去抖后批量交给索引更新。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use notify::{recommended_watcher, RecursiveMode, Watcher};

use super::walk::should_skip_path;

const DEBOUNCE_MS: u64 = 500;
const MAX_BATCH: usize = 1024;

pub struct WatchGuard {
    _watcher: notify::RecommendedWatcher,
}

/// 监听一组根目录；事件去抖后回调（回调在独立线程中执行）。
pub fn start(
    roots: &[String],
    callback: impl Fn(Vec<PathBuf>) + Send + 'static,
) -> Result<WatchGuard, String> {
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = recommended_watcher(move |result| {
        let _ = tx.send(result);
    })
    .map_err(|error| error.to_string())?;
    for root in roots {
        watcher
            .watch(Path::new(root), RecursiveMode::Recursive)
            .map_err(|error| error.to_string())?;
    }
    std::thread::spawn(move || {
        let mut pending: HashSet<PathBuf> = HashSet::new();
        loop {
            match rx.recv_timeout(Duration::from_millis(DEBOUNCE_MS)) {
                Ok(Ok(event)) => {
                    for path in event.paths {
                        if pending.len() >= MAX_BATCH {
                            break;
                        }
                        // macOS APFS firmlink 重复路径：与遍历共用同一跳过规则，
                        // 避免 `/System/Volumes/Data/...` 事件把重复条目写回索引。
                        if should_skip_path(&path) {
                            continue;
                        }
                        pending.insert(path);
                    }
                    if pending.len() >= MAX_BATCH {
                        callback(pending.drain().collect());
                    }
                }
                Ok(Err(error)) => {
                    eprintln!("[files] 文件监听事件错误: {error}");
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !pending.is_empty() {
                        callback(pending.drain().collect());
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    Ok(WatchGuard { _watcher: watcher })
}
