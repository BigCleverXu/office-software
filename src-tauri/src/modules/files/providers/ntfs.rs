//! NTFS 快速索引：通过 Windows 索引服务枚举卷（USN 枚举）并按 USN 日志增量更新。
//!
//! 只索引用户选中的目录：先建父链，再从每个根目录向下遍历；不在根下的条目丢弃。

#![cfg(windows)]

use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path};

use serde_json::Value;

use super::super::index::FilesIndex;
use super::super::win_svc;

pub const REASON_FILE_CREATE: u32 = 0x100;
pub const REASON_FILE_DELETE: u32 = 0x200;
pub const REASON_RENAME_OLD: u32 = 0x1000;
pub const REASON_RENAME_NEW: u32 = 0x2000;
pub const REASON_CLOSE: u32 = 0x8000_0000;

const DRIVE_ROOT_FRN: u64 = 5;
/// NTFS 文件引用号高 16 位是序列号，索引只使用低 48 位记录号。
const FRN_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

fn record_number(reference: u64) -> u64 {
    reference & FRN_MASK
}

pub struct DriveState {
    pub drive: String,
    pub journal: u64,
    pub next: u64,
    pub frn: HashMap<u64, u32>,
    root_frns: HashMap<u64, u32>,
}

pub struct NtfsState {
    pub drives: Vec<DriveState>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PollOutcome {
    Unchanged,
    Changed,
    Rebuild,
}

fn drive_of(root: &str) -> Option<String> {
    let path = Path::new(root);
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        let text = prefix.as_os_str().to_string_lossy().to_string();
        let text = text.trim_end_matches('\\');
        if text.len() == 2 && text.ends_with(':') {
            return Some(text.to_string());
        }
    }
    None
}

fn components_of(root: &str) -> Vec<String> {
    let path = Path::new(root);
    path.components()
        .filter_map(|component| match component {
            Component::Normal(value) => Some(value.to_string_lossy().to_string()),
            _ => None,
        })
        .collect()
}

fn find_child_by_name(
    children: &HashMap<u64, Vec<u64>>,
    nodes: &HashMap<u64, (u64, bool, String)>,
    parent: u64,
    name: &str,
) -> Option<u64> {
    children.get(&parent)?.iter().copied().find(|child| {
        nodes
            .get(child)
            .map(|(_, _, current)| current.eq_ignore_ascii_case(name))
            .unwrap_or(false)
    })
}

fn resolve_frn(
    root: &str,
    nodes: &HashMap<u64, (u64, bool, String)>,
    children: &HashMap<u64, Vec<u64>>,
) -> Option<u64> {
    let components = components_of(root);
    if components.is_empty() {
        return children
            .get(&DRIVE_ROOT_FRN)
            .filter(|list| !list.is_empty())
            .map(|_| DRIVE_ROOT_FRN);
    }
    let mut current = DRIVE_ROOT_FRN;
    for component in components {
        current = find_child_by_name(children, nodes, current, &component)?;
    }
    Some(current)
}

/// 建立所有选中根目录的索引；失败时由调用方回退到用户态遍历。
pub fn scan(
    index: &mut FilesIndex,
    roots: &[String],
    limit: usize,
    progress: &mut dyn FnMut(i64, i64, &Path),
) -> Result<(NtfsState, usize), String> {
    let mut by_drive: HashMap<String, Vec<String>> = HashMap::new();
    for root in roots {
        let Some(drive) = drive_of(root) else {
            return Err("根目录不在本地磁盘".to_string());
        };
        by_drive.entry(drive).or_default().push(root.clone());
    }
    let mut states = Vec::new();
    let mut total = 0usize;
    for (drive, drive_roots) in by_drive {
        let (state, count) = scan_drive(index, &drive, &drive_roots, limit, progress)?;
        total += count;
        states.push(state);
    }
    Ok((NtfsState { drives: states }, total))
}

fn scan_drive(
    index: &mut FilesIndex,
    drive: &str,
    roots: &[String],
    limit: usize,
    progress: &mut dyn FnMut(i64, i64, &Path),
) -> Result<(DriveState, usize), String> {
    // 先取 USN 游标，再枚举卷；扫描期间发生的变化随后由 USN 回放补齐。
    let cursor = win_svc::read_usn(drive, 0, 0)?;
    let mut nodes: HashMap<u64, (u64, bool, String)> = HashMap::new();
    let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut start = 0u64;
    let mut total = 0i64;
    loop {
        let page = win_svc::enumerate(drive, start)?;
        if page.records.is_empty() {
            break;
        }
        for (frn, parent, dir, name) in page.records {
            let frn = record_number(frn);
            let parent = record_number(parent);
            if frn == 0 {
                continue;
            }
            children.entry(parent).or_default().push(frn);
            nodes.insert(frn, (parent, dir, name));
            total += 1;
            if nodes.len() >= limit {
                break;
            }
        }
        if total % 1000 < 250 {
            progress(nodes.len() as i64, 0, Path::new(drive));
        }
        if nodes.len() >= limit || page.next == 0 || page.next == start {
            break;
        }
        start = page.next;
    }

    let mut frn: HashMap<u64, u32> = HashMap::new();
    let mut root_frns: HashMap<u64, u32> = HashMap::new();
    if nodes.is_empty() {
        return Err("NTFS 枚举结果为空".to_string());
    }
    if children
        .get(&DRIVE_ROOT_FRN)
        .map(|list| list.is_empty())
        .unwrap_or(true)
    {
        return Err("NTFS 枚举缺少根目录内容".to_string());
    }
    for root in roots {
        let Some(root_frn) = resolve_frn(root, &nodes, &children) else {
            return Err(format!("无法定位根目录: {root}"));
        };
        let Some(root_id) = index.root_id_of_path(root) else {
            continue;
        };
        root_frns.insert(root_frn, root_id);
        let mut queue: VecDeque<(u64, u32)> = VecDeque::new();
        if let Some(list) = children.get(&root_frn) {
            for child in list {
                if let Some((_, dir, name)) = nodes.get(child) {
                    let id = index.insert_child_unchecked(root_id, name, *dir, 0, 0);
                    frn.insert(*child, id);
                    if *dir {
                        queue.push_back((*child, id));
                    }
                }
            }
        }
        while let Some((parent_frn, parent_id)) = queue.pop_front() {
            if frn.len() >= limit {
                break;
            }
            let Some(list) = children.get(&parent_frn) else {
                continue;
            };
            for child in list {
                if let Some((_, dir, name)) = nodes.get(child) {
                    let id = index.insert_child_unchecked(parent_id, name, *dir, 0, 0);
                    frn.insert(*child, id);
                    if *dir {
                        queue.push_back((*child, id));
                    }
                }
            }
            if frn.len() % 1000 < 50 {
                progress(frn.len() as i64, nodes.len() as i64, Path::new(root));
            }
        }
    }
    progress(frn.len() as i64, nodes.len() as i64, Path::new(drive));
    Ok((
        DriveState {
            drive: drive.to_string(),
            journal: cursor.journal,
            next: cursor.next,
            frn,
            root_frns,
        },
        nodes.len(),
    ))
}

/// 拉取并应用一轮 USN 变更；目录改名等复杂变更返回 `Rebuild`。
pub fn poll(index: &mut FilesIndex, state: &mut NtfsState) -> PollOutcome {
    let mut changed = false;
    for drive in &mut state.drives {
        let page = match win_svc::read_usn(&drive.drive, drive.journal, drive.next) {
            Ok(page) => page,
            Err(_) => continue,
        };
        if page.journal != drive.journal {
            return PollOutcome::Rebuild;
        }
        drive.next = page.next;
        for (frn, parent, dir, reason, name) in page.records {
            let frn = record_number(frn);
            let parent = record_number(parent);
            if frn == 0 {
                continue;
            }
            if reason & REASON_FILE_DELETE != 0 {
                if let Some(id) = drive.frn.remove(&frn) {
                    index.remove_id(id);
                    changed = true;
                }
                continue;
            }
            if reason & REASON_RENAME_OLD != 0 && reason & REASON_RENAME_NEW == 0 {
                if let Some(id) = drive.frn.remove(&frn) {
                    let was_dir = index
                        .entries
                        .get(id as usize)
                        .map(|entry| entry.is_dir())
                        .unwrap_or(false);
                    index.remove_id(id);
                    changed = true;
                    if was_dir {
                        return PollOutcome::Rebuild;
                    }
                }
                continue;
            }
            if reason & (REASON_FILE_CREATE | REASON_RENAME_NEW | REASON_CLOSE) == 0 {
                continue;
            }
            let parent_id = drive
                .frn
                .get(&parent)
                .copied()
                .or_else(|| drive.root_frns.get(&parent).copied());
            let Some(parent_id) = parent_id else {
                // 父目录不在索引内：可能在根外，也可能是竞态；触发一次重建更稳妥。
                if dir {
                    return PollOutcome::Rebuild;
                }
                continue;
            };
            let id = index.insert_child(parent_id, &name, dir, 0, 0);
            drive.frn.insert(frn, id);
            changed = true;
        }
    }
    if changed {
        PollOutcome::Changed
    } else {
        PollOutcome::Unchanged
    }
}

/// 引擎状态：`false` 表示服务未安装或未运行。
pub fn available() -> bool {
    win_svc::ping()
}

pub fn status() -> Value {
    let available = available();
    serde_json::json!({ "available": available, "engine": if available { "ntfs" } else { "walker" } })
}
