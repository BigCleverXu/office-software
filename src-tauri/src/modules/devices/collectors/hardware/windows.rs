//! Windows 硬件信息采集：通过 `wmi` 查询机型、主板、BIOS 与 CPU。
//!
//! 所有查询都是阻塞调用，运行在调用线程上（外层已通过 `spawn_blocking` 执行）。
//! 每个 WMI 类独立查询：单个类失败只记录告警，其余段仍正常返回；全部失败才把
//! 该段标记为失败。

use std::collections::HashMap;

use serde_json::Value;
use wmi::{Variant, WMIConnection};

use super::super::Section;
use super::windows_mapping;
use crate::modules::devices::model::HardwareInfo;

// `TotalPhysicalMemory` 一并查询以核对整机容量；内存展示值仍由 sysinfo 采集。
const COMPUTER_SYSTEM: &str =
    "SELECT Manufacturer, Model, TotalPhysicalMemory FROM Win32_ComputerSystem";
const BASEBOARD: &str = "SELECT Manufacturer, Product, Version, SerialNumber FROM Win32_BaseBoard";
const BIOS: &str =
    "SELECT Manufacturer, SMBIOSBIOSVersion, ReleaseDate, SerialNumber FROM Win32_BIOS";
const PROCESSOR: &str = "SELECT Name, Manufacturer, NumberOfCores, NumberOfLogicalProcessors, \
     MaxClockSpeed, L2CacheSize, L3CacheSize, SocketDesignation FROM Win32_Processor";

pub fn collect() -> Section<HardwareInfo> {
    // wmi 0.18 会在创建连接时自动初始化 COM（CoIncrementMTAUsage），无需手动管理。
    let connection = match WMIConnection::new() {
        Ok(connection) => connection,
        Err(error) => return Section::failed(format!("初始化 WMI 连接失败：{error}")),
    };

    let mut warnings = Vec::new();
    let mut succeeded = 0usize;

    let computer = query_rows(
        &connection,
        COMPUTER_SYSTEM,
        "Win32_ComputerSystem",
        &mut warnings,
        &mut succeeded,
    );
    let baseboard = query_rows(
        &connection,
        BASEBOARD,
        "Win32_BaseBoard",
        &mut warnings,
        &mut succeeded,
    );
    let bios = query_rows(
        &connection,
        BIOS,
        "Win32_BIOS",
        &mut warnings,
        &mut succeeded,
    );
    let processor = query_rows(
        &connection,
        PROCESSOR,
        "Win32_Processor",
        &mut warnings,
        &mut succeeded,
    );

    if succeeded == 0 {
        return Section {
            data: None,
            failed: true,
            warnings,
        };
    }

    Section {
        data: Some(windows_mapping::build_hardware_info(
            &computer, &baseboard, &bios, &processor,
        )),
        failed: false,
        warnings,
    }
}

/// 执行一次 WMI 原始查询，并把每行转成 JSON，交给纯映射函数处理。
fn query_rows(
    connection: &WMIConnection,
    query: &str,
    class: &str,
    warnings: &mut Vec<String>,
    succeeded: &mut usize,
) -> Vec<Value> {
    match connection.raw_query::<HashMap<String, Variant>>(query) {
        Ok(rows) => {
            *succeeded += 1;
            rows.iter()
                .filter_map(|row| serde_json::to_value(row).ok())
                .collect()
        }
        Err(error) => {
            warnings.push(format!("查询 {class} 失败：{error}"));
            Vec::new()
        }
    }
}
