//! 用户态遍历：首次建索引与单目录补齐的兜底数据源。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;
use walkdir::WalkDir;

use super::super::index::{mtime_seconds, FilesIndex};

/// 只跳过系统虚拟目录；隐藏目录与 node_modules 等正常收录。
pub fn should_skip_dir(name: &str) -> bool {
    matches!(name, "$RECYCLE.BIN" | "System Volume Information")
}

/// macOS APFS firmlink 重复路径：跳过 `/System/Volumes` 整棵子树，
/// 避免同一文件同时以 `/Users/...` 与 `/System/Volumes/Data/Users/...` 收录。
/// 其他平台没有该路径结构，恒返回 false。
///
/// 遍历、计数、增量扫描与监听共用该判定，保证四处规则一致。
pub fn should_skip_path(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        let text = path.to_string_lossy();
        text == "/System/Volumes" || text.starts_with("/System/Volumes/")
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn walk_filter(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 {
        return true;
    }
    if should_skip_path(entry.path()) {
        return false;
    }
    if entry.file_type().is_symlink() {
        return false;
    }
    if entry.file_type().is_dir() && should_skip_dir(&entry.file_name().to_string_lossy()) {
        return false;
    }
    true
}

fn insert_from_dir(
    dir: &Path,
    index: &mut FilesIndex,
    total: &mut i64,
    progress: &mut dyn FnMut(i64, &Path),
) {
    let Some(dir_id) = index.find_path(&dir.to_string_lossy()) else {
        return;
    };
    let mut dir_ids: HashMap<PathBuf, u32> = HashMap::new();
    dir_ids.insert(dir.to_path_buf(), dir_id);
    let walker = WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(walk_filter);
    for entry in walker.filter_map(Result::ok) {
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
        let Some(parent_path) = path.parent() else {
            continue;
        };
        let Some(parent_id) = dir_ids.get(parent_path).copied() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = metadata.is_dir();
        let id = index.insert_child_unchecked(
            parent_id,
            &name,
            is_dir,
            if is_dir { 0 } else { metadata.len() },
            mtime_seconds(metadata.modified().ok()),
        );
        if is_dir {
            dir_ids.insert(path.to_path_buf(), id);
        }
        *total += 1;
        if *total % 500 == 0 {
            progress(*total, path);
        }
        if *total % 5_000 == 0 {
            std::thread::yield_now();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// 扫描一个根目录；`base` 为已累计的条目数，`progress` 收到累计值。
pub fn scan_root(
    root: &str,
    index: &mut FilesIndex,
    base: i64,
    progress: &mut dyn FnMut(i64, &Path),
) {
    let root_path = PathBuf::from(root);
    if !root_path.is_dir() || index.root_id_of_path(root).is_none() {
        return;
    }
    let mut total = base;
    insert_from_dir(&root_path, index, &mut total, progress);
    progress(total, &root_path);
}

/// 补齐单个目录（新增目录或监听事件触发的兜底）。
pub fn scan_subtree(
    dir: &Path,
    index: &mut FilesIndex,
    total: &mut i64,
    progress: &mut dyn FnMut(i64, &Path),
) {
    insert_from_dir(dir, index, total, progress);
}

/// 统计一个根目录下的条目总数（与索引使用相同跳过规则，只遍历不取元数据）。
///
/// 不再受条目上限约束：计数始终覆盖全部可访问条目。
pub fn count_root(root: &str, progress: &mut dyn FnMut(i64)) -> Result<i64, String> {
    let root_path = PathBuf::from(root);
    if !root_path.is_dir() {
        return Err(format!("无法读取磁盘 {root}"));
    }
    let mut count = 0i64;
    let walker = WalkDir::new(&root_path)
        .follow_links(false)
        .into_iter()
        .filter_entry(walk_filter);
    for entry in walker {
        let Ok(entry) = entry else {
            continue;
        };
        if entry.depth() == 0 {
            continue;
        }
        count += 1;
        if count % 2000 == 0 {
            progress(count);
        }
        if count % 5_000 == 0 {
            std::thread::yield_now();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    progress(count);
    Ok(count)
}

/// 首次全盘索引：分批写入活动索引，扫描期间即可搜到已索引文件。
///
/// 返回累计条目数；不再因条目上限提前停止。根目录不可读时返回 Err。
pub fn scan_root_incremental(
    root: &str,
    index: &Arc<RwLock<FilesIndex>>,
    base: i64,
    progress: &mut dyn FnMut(i64, &Path),
) -> Result<i64, String> {
    let root_path = PathBuf::from(root);
    let root_id = index
        .read()
        .root_id_of_path(root)
        .ok_or_else(|| format!("无法索引 {root}"))?;
    if !root_path.is_dir() {
        return Err(format!("无法读取磁盘 {root}"));
    }
    let mut total = base;
    let mut dir_ids: HashMap<PathBuf, u32> = HashMap::new();
    dir_ids.insert(root_path.clone(), root_id);
    let mut batch: Vec<(u32, String, bool, u64, u32)> = Vec::new();

    let flush = |batch: &mut Vec<(u32, String, bool, u64, u32)>,
                 index: &Arc<RwLock<FilesIndex>>| {
        if batch.is_empty() {
            return;
        }
        let mut guard = index.write();
        for (parent, name, is_dir, size, mtime) in batch.drain(..) {
            guard.insert_child_unchecked(parent, &name, is_dir, size, mtime);
        }
    };

    let walker = WalkDir::new(&root_path)
        .follow_links(false)
        .into_iter()
        .filter_entry(walk_filter);
    let mut first_error = true;
    for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                if first_error {
                    first_error = false;
                    eprintln!("[files] 跳过无法读取的路径: {error}");
                }
                continue;
            }
        };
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
        let Some(parent_path) = path.parent() else {
            continue;
        };
        let Some(parent_id) = dir_ids.get(parent_path).copied() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = metadata.is_dir();
        if is_dir {
            flush(&mut batch, index);
            let mut guard = index.write();
            let id = guard.insert_child_unchecked(parent_id, &name, true, 0, 0);
            drop(guard);
            dir_ids.insert(path.to_path_buf(), id);
        } else {
            batch.push((
                parent_id,
                name,
                false,
                metadata.len(),
                mtime_seconds(metadata.modified().ok()),
            ));
            if batch.len() >= 500 {
                flush(&mut batch, index);
            }
        }
        total += 1;
        if total % 500 == 0 {
            progress(total, path);
        }
        if total % 5_000 == 0 {
            std::thread::yield_now();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    flush(&mut batch, index);
    progress(total, &root_path);
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_apfs_firmlink_repeat_paths() {
        #[cfg(target_os = "macos")]
        {
            assert!(should_skip_path(Path::new("/System/Volumes")));
            assert!(should_skip_path(Path::new(
                "/System/Volumes/Data/Users/demo"
            )));
            assert!(!should_skip_path(Path::new("/Users/demo")));
            assert!(!should_skip_path(Path::new("/System/Library")));
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert!(!should_skip_path(Path::new(
                "/System/Volumes/Data/Users/demo"
            )));
        }
    }

    #[test]
    fn count_root_has_no_upper_bound() {
        let root = std::env::temp_dir().join(format!("rfidx-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for index in 0..16 {
            std::fs::write(root.join(format!("file-{index}.txt")), b"x").unwrap();
        }
        let count = count_root(&root.to_string_lossy(), &mut |_| {}).unwrap();
        assert_eq!(count, 16);
        let _ = std::fs::remove_dir_all(&root);
    }
}
