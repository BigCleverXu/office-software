//! 系统性能采样：持有 sysinfo 的 `System` / `Disks` / `Networks` / `Gpus` / `Users`。
//!
//! 磁盘、网络与进程磁盘速率通过两次采样累计值差分除以实际间隔得到；
//! 首次采样没有历史基线，速率统一为 0。任何初始化或刷新失败都降级为
//! `warnings` 与空数组，不 panic。

use std::cell::RefCell;
use std::collections::HashMap;

use sysinfo::{
    CpuRefreshKind, Disks, Gpus, MemoryRefreshKind, Networks, RefreshKind, System, Uid, Users,
};

use super::model::{
    CoreMetric, CpuMetrics, DiskMetric, GpuMetric, MemoryMetrics, NetworkMetric, ProcessInfo,
    SwapMetrics, SystemMetrics, TaskRefreshScope,
};
use super::processes;

pub struct SystemSampler {
    system: Option<System>,
    disks: Option<Disks>,
    networks: Option<Networks>,
    users: Option<Users>,
    init_warnings: Vec<String>,
    last_metrics_ms: Option<i64>,
    last_processes_ms: Option<i64>,
    disk_totals: HashMap<String, (u64, u64)>,
    net_totals: HashMap<String, (u64, u64)>,
    process_disk_totals: HashMap<u32, (u64, u64)>,
}

/// 一轮采样结果。分段的失败原因已进入对应的 warnings 列表。
pub struct Collection {
    pub metrics: Option<SystemMetrics>,
    pub metrics_warnings: Vec<String>,
    pub processes: Option<Vec<ProcessInfo>>,
    pub process_warnings: Vec<String>,
}

impl SystemSampler {
    pub fn new() -> Self {
        let mut init_warnings = Vec::new();

        let system = match System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        ) {
            Ok(system) => Some(system),
            Err(error) => {
                init_warnings.push(format!("系统指标初始化失败：{error}"));
                None
            }
        };

        let disks = match Disks::new_with_refreshed_list() {
            Ok(disks) => Some(disks),
            Err(error) => {
                init_warnings.push(format!("磁盘信息初始化失败：{error}"));
                None
            }
        };

        let networks = match Networks::new_with_refreshed_list() {
            Ok(networks) => Some(networks),
            Err(error) => {
                init_warnings.push(format!("网络信息初始化失败：{error}"));
                None
            }
        };

        let users = match Users::new_with_refreshed_list() {
            Ok(users) => Some(users),
            Err(error) => {
                init_warnings.push(format!("用户信息不可用：{error}"));
                None
            }
        };

        Self {
            system,
            disks,
            networks,
            users,
            init_warnings,
            last_metrics_ms: None,
            last_processes_ms: None,
            disk_totals: HashMap::new(),
            net_totals: HashMap::new(),
            process_disk_totals: HashMap::new(),
        }
    }

    /// 按范围采样。指标与进程各自维护时间基线，避免分段刷新时速率被拉偏。
    pub fn collect(&mut self, scope: TaskRefreshScope, now_ms: i64) -> Collection {
        let metrics_elapsed_secs = elapsed_seconds(self.last_metrics_ms, now_ms);
        let process_elapsed_secs = elapsed_seconds(self.last_processes_ms, now_ms);

        let mut metrics = None;
        let mut metrics_warnings = Vec::new();
        if scope.includes_metrics() {
            metrics_warnings.extend(self.init_warnings.iter().cloned());
            match self.collect_metrics(metrics_elapsed_secs) {
                Ok((value, mut extra)) => {
                    metrics = Some(value);
                    metrics_warnings.append(&mut extra);
                }
                Err(message) => metrics_warnings.push(message),
            }
            self.last_metrics_ms = Some(now_ms);
        }

        let mut processes = None;
        let mut process_warnings = Vec::new();
        if scope.includes_processes() {
            process_warnings.extend(self.init_warnings.iter().cloned());
            match self.collect_processes(process_elapsed_secs) {
                Ok((rows, mut extra)) => {
                    processes = Some(rows);
                    process_warnings.append(&mut extra);
                }
                Err(message) => process_warnings.push(message),
            }
            self.last_processes_ms = Some(now_ms);
        }

        Collection {
            metrics,
            metrics_warnings,
            processes,
            process_warnings,
        }
    }

    fn collect_metrics(
        &mut self,
        elapsed_secs: f64,
    ) -> Result<(SystemMetrics, Vec<String>), String> {
        let mut warnings = Vec::new();
        let system = self
            .system
            .as_mut()
            .ok_or_else(|| "系统指标不可用".to_string())?;

        system.refresh_cpu_all();
        system.refresh_memory();

        let mut frequencies = Vec::new();
        let per_core = system
            .cpus()
            .iter()
            .enumerate()
            .map(|(index, cpu)| {
                let frequency = cpu.frequency();
                if frequency > 0 {
                    frequencies.push(frequency);
                }
                CoreMetric {
                    index,
                    usage_percent: cpu.usage(),
                    frequency_mhz: (frequency > 0).then_some(frequency),
                }
            })
            .collect();
        let frequency_mhz = if frequencies.is_empty() {
            None
        } else {
            Some(frequencies.iter().sum::<u64>() / frequencies.len() as u64)
        };
        let load_average = System::load_average()
            .ok()
            .map(|average| [average.one, average.five, average.fifteen]);
        let cpu = CpuMetrics {
            usage_percent: system.global_cpu_usage(),
            per_core,
            frequency_mhz,
            load_average,
        };

        let total = system.total_memory();
        let used = system.used_memory();
        let available = system.available_memory();
        let memory = MemoryMetrics {
            total_bytes: total,
            used_bytes: used,
            available_bytes: available,
            usage_percent: percent(used, total),
        };
        let swap = SwapMetrics {
            total_bytes: system.total_swap(),
            used_bytes: system.used_swap(),
        };

        let (disks, mut disk_warnings) =
            collect_disks(&mut self.disks, &mut self.disk_totals, elapsed_secs);
        warnings.append(&mut disk_warnings);

        let (networks, mut net_warnings) =
            collect_networks(&mut self.networks, &mut self.net_totals, elapsed_secs);
        warnings.append(&mut net_warnings);

        let (gpus, mut gpu_warnings) = collect_gpus();
        warnings.append(&mut gpu_warnings);

        Ok((
            SystemMetrics {
                cpu,
                memory,
                swap,
                disks,
                networks,
                gpus,
            },
            warnings,
        ))
    }

    fn collect_processes(
        &mut self,
        elapsed_secs: f64,
    ) -> Result<(Vec<ProcessInfo>, Vec<String>), String> {
        let system = self
            .system
            .as_mut()
            .ok_or_else(|| "进程信息不可用".to_string())?;
        Ok(processes::collect(
            system,
            self.users.as_ref(),
            &mut self.process_disk_totals,
            elapsed_secs,
        ))
    }

    /// 结束单个进程或进程树；返回 `Err` 时包含中文可读原因。
    pub fn kill(&mut self, pid: u32, start_time: u64, tree: bool) -> Result<(), String> {
        let system = self
            .system
            .as_mut()
            .ok_or_else(|| "进程信息不可用，无法结束进程".to_string())?;
        let current_pid = sysinfo::get_current_pid().ok().map(|pid| pid.as_u32());
        if tree {
            processes::kill_tree(system, pid, start_time, current_pid)
        } else {
            processes::kill_single(system, pid, start_time, current_pid)
        }
    }
}

impl Default for SystemSampler {
    fn default() -> Self {
        Self::new()
    }
}

fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        used as f64 / total as f64 * 100.0
    }
}

/// 两次采样之间的实际间隔（秒）；首次或时钟回退时为 0。
pub(crate) fn elapsed_seconds(previous_ms: Option<i64>, now_ms: i64) -> f64 {
    match previous_ms {
        Some(previous) if now_ms > previous => (now_ms - previous) as f64 / 1000.0,
        _ => 0.0,
    }
}

/// 按累计值差分计算每秒速率；首次采样、计数回退或间隔为 0 时返回 0。
pub(crate) fn rate_per_second(
    previous_total: Option<u64>,
    current_total: u64,
    elapsed_secs: f64,
) -> u64 {
    if elapsed_secs <= 0.0 {
        return 0;
    }
    match previous_total {
        Some(previous) if current_total >= previous => {
            let rate = (current_total - previous) as f64 / elapsed_secs;
            rate.round().min(u64::MAX as f64) as u64
        }
        _ => 0,
    }
}

fn collect_disks(
    disks: &mut Option<Disks>,
    totals: &mut HashMap<String, (u64, u64)>,
    elapsed_secs: f64,
) -> (Vec<DiskMetric>, Vec<String>) {
    let Some(disks) = disks.as_mut() else {
        return (Vec::new(), vec!["磁盘信息不可用".to_string()]);
    };
    disks.refresh(true);

    let mut next_totals = HashMap::with_capacity(disks.len());
    let mut metrics = Vec::with_capacity(disks.len());
    for disk in disks.iter() {
        let mount_point = disk.mount_point().to_string_lossy().to_string();
        // macOS APFS 会把同一容器重复挂载到 /System/Volumes/*，根卷已覆盖容量数据。
        #[cfg(target_os = "macos")]
        if mount_point.starts_with("/System/Volumes/") {
            continue;
        }
        let usage = disk.usage();
        let previous = totals.get(&mount_point).copied();
        let read_bytes_per_sec = rate_per_second(
            previous.map(|(read, _)| read),
            usage.total_read_bytes,
            elapsed_secs,
        );
        let write_bytes_per_sec = rate_per_second(
            previous.map(|(_, write)| write),
            usage.total_written_bytes,
            elapsed_secs,
        );
        next_totals.insert(
            mount_point.clone(),
            (usage.total_read_bytes, usage.total_written_bytes),
        );
        metrics.push(DiskMetric {
            name: disk.name().to_string_lossy().to_string(),
            mount_point,
            file_system: disk.file_system().to_string_lossy().to_string(),
            total_bytes: disk.total_space(),
            available_bytes: disk.available_space(),
            read_bytes_per_sec,
            write_bytes_per_sec,
        });
    }
    *totals = next_totals;
    (metrics, Vec::new())
}

fn collect_networks(
    networks: &mut Option<Networks>,
    totals: &mut HashMap<String, (u64, u64)>,
    elapsed_secs: f64,
) -> (Vec<NetworkMetric>, Vec<String>) {
    let Some(networks) = networks.as_mut() else {
        return (Vec::new(), vec!["网络信息不可用".to_string()]);
    };
    networks.refresh(true);

    let mut next_totals = HashMap::with_capacity(networks.len());
    let mut metrics = Vec::with_capacity(networks.len());
    for (interface, data) in networks.iter() {
        let interface = interface.to_string_lossy().to_string();
        let total_received = data.total_received();
        let total_transmitted = data.total_transmitted();
        let previous = totals.get(&interface).copied();
        let received_bytes_per_sec = rate_per_second(
            previous.map(|(received, _)| received),
            total_received,
            elapsed_secs,
        );
        let transmitted_bytes_per_sec = rate_per_second(
            previous.map(|(_, transmitted)| transmitted),
            total_transmitted,
            elapsed_secs,
        );
        next_totals.insert(interface.clone(), (total_received, total_transmitted));
        metrics.push(NetworkMetric {
            interface,
            received_bytes_per_sec,
            transmitted_bytes_per_sec,
            total_received_bytes: total_received,
            total_transmitted_bytes: total_transmitted,
        });
    }
    *totals = next_totals;
    (metrics, Vec::new())
}

thread_local! {
    /// `sysinfo::Gpus` 在 Windows 下包含 `PDH_HQUERY` 裸指针，不实现 `Send`，
    /// 因而不能存进跨线程共享的 `SystemSampler`。按工作线程各持有一份，
    /// 既保留跨刷新的 GPU 利用率差分，又不要求该类型可跨线程发送。
    static GPU_SAMPLER: RefCell<Option<Gpus>> = const { RefCell::new(None) };
}

fn collect_gpus() -> (Vec<GpuMetric>, Vec<String>) {
    GPU_SAMPLER.with(|cell| {
        let mut sampler = cell.borrow_mut();
        if sampler.is_none() {
            match Gpus::new_with_refreshed_list() {
                Ok(gpus) => *sampler = Some(gpus),
                Err(error) => return (Vec::new(), vec![format!("GPU 信息不可用：{error}")]),
            }
        }
        if let Some(gpus) = sampler.as_mut() {
            gpus.refresh(true);
        }
        (gpu_metrics(sampler.as_ref()), Vec::new())
    })
}

/// GPU 列表为空或初始化失败时返回空数组，由前端显示「当前平台不提供」。
pub(super) fn gpu_metrics(gpus: Option<&Gpus>) -> Vec<GpuMetric> {
    let Some(gpus) = gpus else {
        return Vec::new();
    };
    gpus.iter()
        .map(|gpu| GpuMetric {
            name: gpu.model().map(str::to_string),
            vendor: gpu.vendor().map(str::to_string),
            usage_percent: gpu.usage(),
            memory_total_bytes: gpu.total_memory(),
            memory_used_bytes: gpu.used_memory(),
        })
        .collect()
}

/// 用 `Users` 把 UID 解析为用户名；用户表或 UID 不可得时返回 `None`。
pub(super) fn resolve_user_name(users: Option<&Users>, user_id: Option<&Uid>) -> Option<String> {
    let users = users?;
    let user_id = user_id?;
    users
        .get_user_by_id(user_id)
        .map(|user| user.name().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_sample_has_zero_rate() {
        assert_eq!(rate_per_second(None, 4096, 2.0), 0);
    }

    #[test]
    fn rate_uses_counter_difference_over_interval() {
        assert_eq!(rate_per_second(Some(1000), 5000, 2.0), 2000);
        assert_eq!(rate_per_second(Some(0), 1500, 0.5), 3000);
    }

    #[test]
    fn counter_reset_and_zero_interval_yield_zero() {
        assert_eq!(rate_per_second(Some(5000), 1000, 2.0), 0);
        assert_eq!(rate_per_second(Some(1000), 5000, 0.0), 0);
    }

    #[test]
    fn elapsed_seconds_handles_first_and_clock_rollback() {
        assert_eq!(elapsed_seconds(None, 1_000), 0.0);
        assert_eq!(elapsed_seconds(Some(1_000), 1_000), 0.0);
        assert_eq!(elapsed_seconds(Some(2_000), 1_000), 0.0);
        assert!((elapsed_seconds(Some(1_000), 3_500) - 2.5).abs() < f64::EPSILON);
    }

    #[test]
    fn empty_gpu_and_users_degrade_to_none() {
        assert!(gpu_metrics(None).is_empty());
        assert_eq!(resolve_user_name(None, None), None);
    }
}
