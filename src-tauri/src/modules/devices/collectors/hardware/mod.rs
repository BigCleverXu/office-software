//! 硬件信息采集：机型、主板、BIOS 与 CPU。
//!
//! 平台实现按 `cfg` 分发；不可得字段返回 `None`，不伪造数据。

use super::Section;
use crate::modules::devices::model::HardwareInfo;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
// WMI 行映射是纯函数，测试时在非 Windows 平台也会编译，便于 fixture 驱动单测。
#[cfg(any(target_os = "windows", test))]
mod windows_mapping;

#[cfg(target_os = "macos")]
pub fn collect() -> Section<HardwareInfo> {
    macos::collect()
}

#[cfg(target_os = "windows")]
pub fn collect() -> Section<HardwareInfo> {
    windows::collect()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn collect() -> Section<HardwareInfo> {
    Section::unavailable("当前平台不提供硬件信息")
}
