//! Windows WMI 行到硬件模型的纯映射。
//!
//! Windows 采集器把 `wmi` 的查询结果转成 JSON 行后交给这里，因此该模块不依赖
//! 任何 Windows API，可以在 macOS 上用 fixture 直接做单元测试。

use serde_json::Value;

use crate::modules::devices::model::{
    BaseboardInfo, BiosInfo, ComputerInfo, CpuInfo, HardwareInfo,
};

/// WMI 常见的占位值，视为字段缺失。
const PLACEHOLDERS: [&str; 6] = [
    "none",
    "default string",
    "to be filled by o.e.m.",
    "system serial number",
    "unknown",
    "not specified",
];

pub fn build_hardware_info(
    computer_rows: &[Value],
    baseboard_rows: &[Value],
    bios_rows: &[Value],
    processor_rows: &[Value],
) -> HardwareInfo {
    let bios_serial = bios_rows.first().and_then(|row| text(row, "SerialNumber"));

    let computer = computer_rows.first().and_then(|row| {
        let manufacturer = text(row, "Manufacturer");
        let model = text(row, "Model");
        if manufacturer.is_none() && model.is_none() {
            return None;
        }
        Some(ComputerInfo {
            manufacturer,
            model,
            // Win32_ComputerSystem 没有序列号，回退到 BIOS 序列号。
            serial: bios_serial,
        })
    });

    HardwareInfo {
        computer,
        baseboard: baseboard_rows.first().and_then(baseboard_info),
        bios: bios_rows.first().and_then(bios_info),
        cpu: processor_rows.first().map(cpu_info),
    }
}

fn baseboard_info(row: &Value) -> Option<BaseboardInfo> {
    let info = BaseboardInfo {
        manufacturer: text(row, "Manufacturer"),
        product: text(row, "Product"),
        version: text(row, "Version"),
        serial: text(row, "SerialNumber"),
    };
    if info.manufacturer.is_none()
        && info.product.is_none()
        && info.version.is_none()
        && info.serial.is_none()
    {
        return None;
    }
    Some(info)
}

fn bios_info(row: &Value) -> Option<BiosInfo> {
    let info = BiosInfo {
        vendor: text(row, "Manufacturer"),
        version: text(row, "SMBIOSBIOSVersion"),
        release_date: text(row, "ReleaseDate").as_deref().and_then(parse_cim_date),
    };
    if info.vendor.is_none() && info.version.is_none() && info.release_date.is_none() {
        return None;
    }
    Some(info)
}

fn cpu_info(row: &Value) -> CpuInfo {
    CpuInfo {
        name: text(row, "Name"),
        vendor: text(row, "Manufacturer"),
        physical_cores: unsigned(row, "NumberOfCores").and_then(to_usize),
        logical_cores: unsigned(row, "NumberOfLogicalProcessors").and_then(to_usize),
        // WMI 只有 CurrentClockSpeed / MaxClockSpeed，没有可信的基频。
        base_frequency_mhz: None,
        max_frequency_mhz: unsigned(row, "MaxClockSpeed"),
        l2_cache_kb: unsigned(row, "L2CacheSize"),
        l3_cache_kb: unsigned(row, "L3CacheSize"),
        socket: text(row, "SocketDesignation"),
    }
}

/// 将 CIM 日期时间（如 `20240115000000.000000+000`）格式化为 `2024-01-15`。
pub fn parse_cim_date(value: &str) -> Option<String> {
    let digits: String = value.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    if digits.len() < 8 {
        return None;
    }
    let year = digits.get(0..4)?.parse::<u32>().ok()?;
    let month = digits.get(4..6)?.parse::<u32>().ok()?;
    let day = digits.get(6..8)?.parse::<u32>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn text(row: &Value, key: &str) -> Option<String> {
    let value = row.get(key)?;
    let raw = match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.first()?.as_str()?.to_string(),
        _ => return None,
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || PLACEHOLDERS.contains(&trimmed.to_lowercase().as_str()) {
        return None;
    }
    Some(trimmed.to_string())
}

fn unsigned(row: &Value, key: &str) -> Option<u64> {
    let value = row.get(key)?;
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

fn to_usize(value: u64) -> Option<usize> {
    let value = usize::try_from(value).ok()?;
    (value > 0).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn computer_row() -> Value {
        json!({
            "Manufacturer": "ASUS",
            "Model": "ROG STRIX B650E-F GAMING WIFI",
            "TotalPhysicalMemory": 34359738368u64
        })
    }

    fn baseboard_row() -> Value {
        json!({
            "Manufacturer": "ASUSTeK COMPUTER INC.",
            "Product": "ROG STRIX B650E-F GAMING WIFI",
            "Version": "Rev 1.xx",
            "SerialNumber": "230500123456789"
        })
    }

    fn bios_row() -> Value {
        json!({
            "Manufacturer": "American Megatrends Inc.",
            "SMBIOSBIOSVersion": "2611",
            "ReleaseDate": "20240115000000.000000+000",
            "SerialNumber": "System Serial Number"
        })
    }

    fn processor_row() -> Value {
        json!({
            "Name": "AMD Ryzen 9 7950X 16-Core Processor",
            "Manufacturer": "AuthenticAMD",
            "NumberOfCores": 16,
            "NumberOfLogicalProcessors": 32,
            "MaxClockSpeed": 4500,
            "L2CacheSize": 16384,
            "L3CacheSize": 65536,
            "SocketDesignation": "AM5"
        })
    }

    #[test]
    fn maps_full_wmi_rows() {
        let info = build_hardware_info(
            &[computer_row()],
            &[baseboard_row()],
            &[bios_row()],
            &[processor_row()],
        );

        let computer = info.computer.expect("computer");
        assert_eq!(computer.manufacturer.as_deref(), Some("ASUS"));
        assert_eq!(
            computer.model.as_deref(),
            Some("ROG STRIX B650E-F GAMING WIFI")
        );
        // BIOS 的占位序列号会被过滤，不会挂到整机上。
        assert_eq!(computer.serial, None);

        let baseboard = info.baseboard.expect("baseboard");
        assert_eq!(
            baseboard.manufacturer.as_deref(),
            Some("ASUSTeK COMPUTER INC.")
        );
        assert_eq!(
            baseboard.product.as_deref(),
            Some("ROG STRIX B650E-F GAMING WIFI")
        );
        assert_eq!(baseboard.version.as_deref(), Some("Rev 1.xx"));
        assert_eq!(baseboard.serial.as_deref(), Some("230500123456789"));

        let bios = info.bios.expect("bios");
        assert_eq!(bios.vendor.as_deref(), Some("American Megatrends Inc."));
        assert_eq!(bios.version.as_deref(), Some("2611"));
        assert_eq!(bios.release_date.as_deref(), Some("2024-01-15"));

        let cpu = info.cpu.expect("cpu");
        assert_eq!(
            cpu.name.as_deref(),
            Some("AMD Ryzen 9 7950X 16-Core Processor")
        );
        assert_eq!(cpu.vendor.as_deref(), Some("AuthenticAMD"));
        assert_eq!(cpu.physical_cores, Some(16));
        assert_eq!(cpu.logical_cores, Some(32));
        assert_eq!(cpu.max_frequency_mhz, Some(4500));
        assert_eq!(cpu.l2_cache_kb, Some(16384));
        assert_eq!(cpu.l3_cache_kb, Some(65536));
        assert_eq!(cpu.socket.as_deref(), Some("AM5"));
        assert_eq!(cpu.base_frequency_mhz, None);
    }

    #[test]
    fn missing_rows_produce_empty_sections() {
        let info = build_hardware_info(&[], &[], &[], &[]);
        assert!(info.computer.is_none());
        assert!(info.baseboard.is_none());
        assert!(info.bios.is_none());
        assert!(info.cpu.is_none());
    }

    #[test]
    fn placeholder_values_are_treated_as_missing() {
        let value = json!({
            "Manufacturer": "To Be Filled By O.E.M.",
            "Product": "  ",
            "Version": "Default string",
            "SerialNumber": "None"
        });
        assert!(baseboard_info(&value).is_none());
    }

    #[test]
    fn numeric_fields_accept_strings_and_zero_becomes_none() {
        let row = json!({
            "Name": "Intel Core i7",
            "NumberOfCores": "0",
            "NumberOfLogicalProcessors": "16",
            "MaxClockSpeed": null
        });
        let cpu = cpu_info(&row);
        assert_eq!(cpu.physical_cores, None);
        assert_eq!(cpu.logical_cores, Some(16));
        assert_eq!(cpu.max_frequency_mhz, None);
    }

    #[test]
    fn cim_date_is_formatted() {
        assert_eq!(
            parse_cim_date("20240115000000.000000+000").as_deref(),
            Some("2024-01-15")
        );
        assert_eq!(parse_cim_date("2024").as_deref(), None);
        assert_eq!(parse_cim_date("20241315000000").as_deref(), None);
    }
}
