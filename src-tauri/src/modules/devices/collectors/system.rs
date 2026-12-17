//! 系统、内存与磁盘采集。
//!
//! 使用 `sysinfo` 单实例常驻，避免每次刷新都重新构造 `System`；静态信息直接
//! 读取 `System` 的关联函数，动态信息只刷新所需字段。

use std::sync::OnceLock;

use parking_lot::Mutex;
#[cfg(target_os = "macos")]
use sysinfo::CpuRefreshKind;
use sysinfo::{Disks, MemoryRefreshKind, System};

use super::Section;
use crate::modules::devices::model::{DiskInfo, MemoryInfo, SystemInfo};

static SHARED_SYSTEM: OnceLock<Mutex<Option<System>>> = OnceLock::new();

fn shared_system() -> &'static Mutex<Option<System>> {
    SHARED_SYSTEM.get_or_init(|| Mutex::new(None))
}

/// 在共享 `System` 上执行一次刷新，首次调用时创建实例；创建失败返回中文告警。
fn with_system<T>(update: impl FnOnce(&mut System) -> T) -> Result<T, String> {
    let mut guard = shared_system().lock();
    if guard.is_none() {
        let system = System::new().map_err(|error| format!("初始化系统信息采集失败：{error}"))?;
        *guard = Some(system);
    }
    let system = guard.as_mut().expect("shared system initialized");
    Ok(update(system))
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

/// 从 `long_os_version` 推断 OS 名称（如 `macOS 26.1 Tahoe` → `macOS`）。
fn os_display_name() -> Option<String> {
    if let Ok(long) = System::long_os_version() {
        if let Some(first) = long.split_whitespace().next() {
            if !first.is_empty() {
                return Some(match first {
                    "Mac" => "macOS".to_string(),
                    other => other.to_string(),
                });
            }
        }
    }
    non_empty(System::name().ok())
}

pub fn system() -> Section<SystemInfo> {
    let mut warnings = Vec::new();

    let uptime_seconds = match System::uptime() {
        Ok(uptime) => uptime,
        Err(error) => {
            warnings.push(format!("读取系统运行时长失败：{error}"));
            0
        }
    };

    // sysinfo 提供主要字段；个别平台缺失时用 os_info 兜底。
    let fallback = os_info::get();
    let fallback_name = fallback.os_type().to_string();
    let fallback_version = fallback.version().to_string();
    let os_name =
        os_display_name().or_else(|| (fallback_name != "Unknown").then_some(fallback_name));
    let host_name = non_empty(System::host_name().ok());

    if os_name.is_none() && host_name.is_none() {
        warnings.push("无法读取系统基础信息".to_string());
        return Section {
            data: None,
            failed: true,
            warnings,
        };
    }

    let os_version = non_empty(System::os_version().ok())
        .or_else(|| (fallback_version != "Unknown").then_some(fallback_version));
    let kernel_version = non_empty(System::kernel_version().ok());

    let info = SystemInfo {
        os_name,
        os_version,
        kernel_version,
        host_name,
        arch: System::cpu_arch(),
        uptime_seconds,
    };

    Section {
        data: Some(info),
        failed: false,
        warnings,
    }
}

/// 纯映射函数：便于用固定输入测试内存换算。
pub fn build_memory_info(
    total_bytes: u64,
    used_bytes: u64,
    available_bytes: u64,
    swap_total_bytes: u64,
    swap_used_bytes: u64,
) -> MemoryInfo {
    MemoryInfo {
        total_bytes,
        used_bytes,
        available_bytes,
        usage_percent: percent_of(used_bytes, total_bytes),
        swap_total_bytes,
        swap_used_bytes,
    }
}

pub fn memory() -> Section<MemoryInfo> {
    let result = with_system(|system| {
        system.refresh_memory_specifics(MemoryRefreshKind::everything());
        build_memory_info(
            system.total_memory(),
            system.used_memory(),
            system.available_memory(),
            system.total_swap(),
            system.used_swap(),
        )
    });

    match result {
        Ok(info) => Section::ready(info),
        Err(warning) => Section::failed(warning),
    }
}

/// 纯映射函数：便于用固定输入测试磁盘换算。
pub fn build_disk_info(
    mount_point: &str,
    name: &str,
    file_system: &str,
    total_bytes: u64,
    available_bytes: u64,
    removable: bool,
) -> DiskInfo {
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    DiskInfo {
        mount_point: mount_point.to_string(),
        name: name.to_string(),
        file_system: file_system.to_string(),
        total_bytes,
        available_bytes,
        used_bytes,
        usage_percent: percent_of(used_bytes, total_bytes),
        removable,
    }
}

pub fn disks() -> Section<Vec<DiskInfo>> {
    match Disks::new_with_refreshed_list() {
        Ok(disks) => {
            let mut list: Vec<DiskInfo> = disks
                .iter()
                .map(|disk| {
                    build_disk_info(
                        &disk.mount_point().to_string_lossy(),
                        &disk.name().to_string_lossy(),
                        &disk.file_system().to_string_lossy(),
                        disk.total_space(),
                        disk.available_space(),
                        disk.is_removable(),
                    )
                })
                .collect();
            // macOS 的 APFS 会在 `/System/Volumes/Data` 等路径重复暴露同一容器，
            // 根卷已覆盖可用空间，过滤这些内部挂载点避免展示重复磁盘。
            #[cfg(target_os = "macos")]
            list.retain(|disk| !disk.mount_point.starts_with("/System/Volumes/"));
            list.sort_by(|left, right| left.mount_point.cmp(&right.mount_point));
            list.dedup_by(|left, right| left.mount_point == right.mount_point);
            Section::ready(list)
        }
        Err(error) => Section::failed(format!("读取磁盘信息失败：{error}")),
    }
}

/// CPU 核心与频率，供硬件采集器复用同一 `System` 实例。
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuFacts {
    pub physical_cores: Option<usize>,
    pub logical_cores: Option<usize>,
    pub base_frequency_mhz: Option<u64>,
}

#[cfg(target_os = "macos")]
pub fn cpu_facts() -> CpuFacts {
    let (logical_cores, base_frequency_mhz) = with_system(|system| {
        system.refresh_cpu_specifics(CpuRefreshKind::everything());
        let logical = system.cpus().len();
        let frequency = system
            .cpus()
            .first()
            .map(|cpu| cpu.frequency())
            .unwrap_or(0);
        (logical, frequency)
    })
    .unwrap_or((0, 0));

    CpuFacts {
        physical_cores: System::physical_core_count()
            .ok()
            .filter(|count| *count > 0),
        logical_cores: (logical_cores > 0).then_some(logical_cores),
        base_frequency_mhz: (base_frequency_mhz > 0).then_some(base_frequency_mhz),
    }
}

fn percent_of(part: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    ((part as f64 / total as f64) * 10_000.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_mapping_computes_usage_percent() {
        let info = build_memory_info(
            16 * 1024 * 1024 * 1024,
            8 * 1024 * 1024 * 1024,
            8 * 1024 * 1024 * 1024,
            1024,
            512,
        );
        assert_eq!(info.total_bytes, 16 * 1024 * 1024 * 1024);
        assert_eq!(info.used_bytes, 8 * 1024 * 1024 * 1024);
        assert_eq!(info.available_bytes, 8 * 1024 * 1024 * 1024);
        assert_eq!(info.usage_percent, 50.0);
        assert_eq!(info.swap_total_bytes, 1024);
        assert_eq!(info.swap_used_bytes, 512);
    }

    #[test]
    fn memory_mapping_handles_zero_total() {
        let info = build_memory_info(0, 0, 0, 0, 0);
        assert_eq!(info.usage_percent, 0.0);
    }

    #[test]
    fn disk_mapping_computes_used_and_percent() {
        let disk = build_disk_info("/", "Macintosh HD", "apfs", 1000, 400, false);
        assert_eq!(disk.mount_point, "/");
        assert_eq!(disk.name, "Macintosh HD");
        assert_eq!(disk.file_system, "apfs");
        assert_eq!(disk.total_bytes, 1000);
        assert_eq!(disk.available_bytes, 400);
        assert_eq!(disk.used_bytes, 600);
        assert_eq!(disk.usage_percent, 60.0);
        assert!(!disk.removable);
    }

    #[test]
    fn disk_mapping_saturates_when_available_exceeds_total() {
        let disk = build_disk_info("/data", "Data", "apfs", 100, 200, true);
        assert_eq!(disk.used_bytes, 0);
        assert_eq!(disk.usage_percent, 0.0);
        assert!(disk.removable);
    }
}
