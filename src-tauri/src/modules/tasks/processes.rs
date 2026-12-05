//! 进程采样、进程树构建与结束进程。
//!
//! 进程列表复用同一个 sysinfo `System` 实例；进程磁盘读写通过累计值差分
//! 计算速率。结束进程前必须校验 PID + 启动时间，避免 PID 复用误杀。

use std::collections::{HashMap, HashSet};

use sysinfo::{
    Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind, Users,
};

use super::model::ProcessInfo;
use super::system::{rate_per_second, resolve_user_name};

/// 刷新全部进程并生成前端行数据，同时更新进程磁盘累计值。
pub fn collect(
    system: &mut System,
    users: Option<&Users>,
    disk_totals: &mut HashMap<u32, (u64, u64)>,
    elapsed_secs: f64,
) -> (Vec<ProcessInfo>, Vec<String>) {
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_memory()
            .with_cpu()
            .with_disk_usage()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );

    let mut next_totals = HashMap::with_capacity(system.processes().len());
    let mut rows = Vec::with_capacity(system.processes().len());
    for (pid, process) in system.processes() {
        let pid_value = pid.as_u32();
        let usage = process.disk_usage();
        let previous = disk_totals.get(&pid_value).copied();
        let disk_read_bytes_per_sec = rate_per_second(
            previous.map(|(read, _)| read),
            usage.total_read_bytes,
            elapsed_secs,
        );
        let disk_write_bytes_per_sec = rate_per_second(
            previous.map(|(_, write)| write),
            usage.total_written_bytes,
            elapsed_secs,
        );
        next_totals.insert(
            pid_value,
            (usage.total_read_bytes, usage.total_written_bytes),
        );

        let name = process.name().to_string_lossy().to_string();
        let name = if name.is_empty() {
            format!("进程 {pid_value}")
        } else {
            name
        };
        rows.push(ProcessInfo {
            pid: pid_value,
            parent_pid: process.parent().map(|parent| parent.as_u32()),
            name,
            exe: process.exe().map(|path| path.to_string_lossy().to_string()),
            command: command_of(process),
            user: resolve_user_name(users, process.user_id()),
            status: status_label(process.status()).to_string(),
            cpu_percent: process.cpu_usage(),
            memory_bytes: process.memory(),
            virtual_memory_bytes: process.virtual_memory(),
            disk_read_bytes_per_sec,
            disk_write_bytes_per_sec,
            start_time: process.start_time(),
            run_time_secs: process.run_time(),
        });
    }
    *disk_totals = next_totals;

    // 固定按 PID 升序，保证同一轮快照的顺序可复现；排序交给前端。
    rows.sort_by_key(|row| row.pid);
    (rows, Vec::new())
}

fn command_of(process: &sysinfo::Process) -> Option<String> {
    let parts: Vec<String> = process
        .cmd()
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

fn status_label(status: ProcessStatus) -> &'static str {
    // 收敛为前端认识的少量状态，避免稀有平台状态直接以英文枚举名展示。
    match status {
        ProcessStatus::Idle => "idle",
        ProcessStatus::Run => "run",
        ProcessStatus::Sleep => "sleep",
        ProcessStatus::Stop => "stop",
        ProcessStatus::Zombie => "zombie",
        ProcessStatus::Tracing => "stop",
        ProcessStatus::Dead => "dead",
        ProcessStatus::Wakekill => "unknown",
        ProcessStatus::Waking => "unknown",
        ProcessStatus::Parked => "stop",
        ProcessStatus::LockBlocked => "sleep",
        ProcessStatus::UninterruptibleDiskSleep => "sleep",
        ProcessStatus::Suspended => "stop",
        ProcessStatus::Unknown(_) => "unknown",
    }
}

/// 校验结束目标：禁止 PID 0/1 与当前进程，并核对启动时间防止 PID 复用。
pub fn validate_target(
    pid: u32,
    start_time: u64,
    current_pid: Option<u32>,
    actual_start_time: Option<u64>,
) -> Result<(), String> {
    if pid == 0 || pid == 1 {
        return Err("不能结束系统关键进程（PID 0/1）".to_string());
    }
    if current_pid == Some(pid) {
        return Err("不能结束当前应用自身的进程".to_string());
    }
    match actual_start_time {
        None => Err(format!("进程 {pid} 已退出或不存在")),
        Some(actual) if actual != start_time => {
            Err(format!("进程 {pid} 已重启（PID 已复用），请刷新后重试"))
        }
        Some(_) => Ok(()),
    }
}

/// 结束单个进程；`start_time` 必须与当前进程一致。
pub fn kill_single(
    system: &mut System,
    pid: u32,
    start_time: u64,
    current_pid: Option<u32>,
) -> Result<(), String> {
    let target = Pid::from_u32(pid);
    let targets = [target];
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&targets),
        true,
        ProcessRefreshKind::nothing(),
    );

    let actual_start_time = system.process(target).map(|process| process.start_time());
    validate_target(pid, start_time, current_pid, actual_start_time)?;

    let Some(process) = system.process(target) else {
        return Err(format!("进程 {pid} 已退出或不存在"));
    };
    if process.kill() {
        Ok(())
    } else {
        Err("结束进程失败：权限不足或进程已退出".to_string())
    }
}

/// 结束进程树：按 parentPid 递归收集子进程，叶子优先，最后结束根进程。
pub fn kill_tree(
    system: &mut System,
    pid: u32,
    start_time: u64,
    current_pid: Option<u32>,
) -> Result<(), String> {
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());

    let root = Pid::from_u32(pid);
    let actual_start_time = system.process(root).map(|process| process.start_time());
    validate_target(pid, start_time, current_pid, actual_start_time)?;

    let parent_map: HashMap<u32, u32> = system
        .processes()
        .iter()
        .filter_map(|(child, process)| {
            process
                .parent()
                .map(|parent| (child.as_u32(), parent.as_u32()))
        })
        .collect();
    let mut descendants = collect_descendants(pid, &parent_map);
    // 反转为「子进程先结束」，降低父进程退出后子进程被重新挂载的风险。
    descendants.reverse();

    let mut errors = Vec::new();
    for child in descendants {
        if child == 0 || child == 1 || current_pid == Some(child) {
            continue;
        }
        if let Some(process) = system.process(Pid::from_u32(child)) {
            if !process.kill() {
                errors.push(format!("PID {child} 结束失败（权限不足或已退出）"));
            }
        }
    }

    let root_killed = system
        .process(root)
        .map(|process| process.kill())
        .unwrap_or(false);
    if !root_killed {
        errors.push(format!("PID {pid} 结束失败（权限不足或已退出）"));
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

/// 按 parentPid 递归收集后代 PID（不含根节点，去重且避免环）。
fn collect_descendants(root: u32, parent_map: &HashMap<u32, u32>) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&child, &parent) in parent_map {
        children.entry(parent).or_default().push(child);
    }
    for list in children.values_mut() {
        list.sort_unstable();
    }

    let mut seen = HashSet::new();
    seen.insert(root);
    let mut descendants = Vec::new();
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        if let Some(list) = children.get(&current) {
            for &child in list {
                if seen.insert(child) {
                    descendants.push(child);
                    stack.push(child);
                }
            }
        }
    }
    descendants
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent_map(pairs: &[(u32, u32)]) -> HashMap<u32, u32> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn process_tree_collects_descendants_without_root() {
        let map = parent_map(&[(2, 1), (3, 1), (4, 2), (5, 4), (6, 3)]);
        let mut descendants = collect_descendants(1, &map);
        descendants.sort_unstable();
        assert_eq!(descendants, vec![2, 3, 4, 5, 6]);
        assert!(!collect_descendants(1, &map).contains(&1));
    }

    #[test]
    fn process_tree_is_cycle_safe() {
        let map = parent_map(&[(2, 1), (3, 2), (1, 3)]);
        let descendants = collect_descendants(1, &map);
        assert!(descendants.contains(&2));
        assert!(descendants.contains(&3));
        assert_eq!(
            descendants.iter().filter(|pid| **pid == 1).count(),
            0,
            "根节点不得进入后代列表"
        );
    }

    #[test]
    fn descendants_are_killed_before_parents() {
        let map = parent_map(&[(2, 1), (4, 2)]);
        let mut descendants = collect_descendants(1, &map);
        descendants.reverse();
        let position_two = descendants.iter().position(|pid| *pid == 2).unwrap();
        let position_four = descendants.iter().position(|pid| *pid == 4).unwrap();
        assert!(position_four < position_two);
    }

    #[test]
    fn target_validation_rejects_protected_processes() {
        assert!(validate_target(0, 1, Some(99), Some(1)).is_err());
        assert!(validate_target(1, 1, Some(99), Some(1)).is_err());
        assert!(validate_target(99, 1, Some(99), Some(1)).is_err());
    }

    #[test]
    fn target_validation_detects_pid_reuse() {
        let error = validate_target(42, 1_000, Some(99), Some(2_000)).unwrap_err();
        assert!(error.contains("PID 已复用"));
        let gone = validate_target(42, 1_000, Some(99), None).unwrap_err();
        assert!(gone.contains("已退出"));
        assert!(validate_target(42, 1_000, Some(99), Some(1_000)).is_ok());
    }
}
