//! 采集器入口。
//!
//! 每个采集段独立返回结果，单段失败不会影响其他段；平台实现按 `cfg` 分发到
//! `system` / `hardware` / `peripherals`，不可用平台返回空段与中文告警。

pub mod hardware;
pub mod peripherals;
pub mod system;

use super::model::{DiskInfo, HardwareInfo, MemoryInfo, SystemInfo};
use peripherals::PeripheralScan;

/// 单个采集段的结果。
#[derive(Debug, Clone)]
pub struct Section<T> {
    /// 采集到的数据；`None` 表示本轮不可得（数据源缺失或尚未实现）。
    pub data: Option<T>,
    /// 是否采集失败。失败会计入快照 `partial` / `failed` 状态。
    pub failed: bool,
    /// 该段的告警说明。
    pub warnings: Vec<String>,
}

#[allow(dead_code)]
impl<T> Section<T> {
    pub fn ready(data: T) -> Self {
        Self {
            data: Some(data),
            failed: false,
            warnings: Vec::new(),
        }
    }

    /// 数据源不可用但不算失败：返回空段并附带说明。
    pub fn unavailable(warning: impl Into<String>) -> Self {
        Self {
            data: None,
            failed: false,
            warnings: vec![warning.into()],
        }
    }

    pub fn failed(warning: impl Into<String>) -> Self {
        Self {
            data: None,
            failed: true,
            warnings: vec![warning.into()],
        }
    }
}

/// 执行平台命令并返回标准输出；失败时把 stderr / IO 错误转为可读文本。
#[cfg(target_os = "macos")]
pub(crate) fn run_command(program: &str, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("{program} 退出状态异常")
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn system() -> Section<SystemInfo> {
    system::system()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn system() -> Section<SystemInfo> {
    Section::unavailable("当前平台不提供系统信息")
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn memory() -> Section<MemoryInfo> {
    system::memory()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn memory() -> Section<MemoryInfo> {
    Section::unavailable("当前平台不提供内存信息")
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub fn disks() -> Section<Vec<DiskInfo>> {
    system::disks()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn disks() -> Section<Vec<DiskInfo>> {
    Section::unavailable("当前平台不提供磁盘信息")
}

pub fn hardware() -> Section<HardwareInfo> {
    hardware::collect()
}

pub fn peripherals() -> Section<PeripheralScan> {
    peripherals::collect()
}
