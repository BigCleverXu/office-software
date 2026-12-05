//! macOS 硬件信息采集。
//!
//! 数据源：
//! - `system_profiler SPHardwareDataType -json`：机型、芯片、序列号、固件版本。
//! - `ioreg -rd1 -c IOPlatformExpertDevice`：`model`、`target-type` 与平台序列号。
//! - `sysinfo`：CPU 物理/逻辑核心数与频率。

use serde_json::Value;

use super::super::run_command;
use super::super::system::{cpu_facts, CpuFacts};
use super::super::Section;
use crate::modules::devices::model::{
    BaseboardInfo, BiosInfo, ComputerInfo, CpuInfo, HardwareInfo,
};

const MANUFACTURER: &str = "Apple Inc.";

pub fn collect() -> Section<HardwareInfo> {
    let payload = match run_command("system_profiler", &["SPHardwareDataType", "-json"]) {
        Ok(text) => text,
        Err(error) => return Section::failed(format!("读取 macOS 硬件信息失败：{error}")),
    };
    let value: Value = match serde_json::from_str(&payload) {
        Ok(value) => value,
        Err(error) => return Section::failed(format!("解析 macOS 硬件信息失败：{error}")),
    };
    let Some(facts) = parse_hardware_value(&value) else {
        return Section::failed("macOS 硬件信息缺少 SPHardwareDataType 数据");
    };

    let mut warnings = Vec::new();
    let ioreg = match run_command("ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"]) {
        Ok(text) => parse_ioreg(&text),
        Err(error) => {
            warnings.push(format!("读取主板标识失败：{error}"));
            IoregFacts::default()
        }
    };

    let cpu = cpu_facts();
    Section {
        data: Some(build_hardware_info(&facts, &ioreg, &cpu)),
        failed: false,
        warnings,
    }
}

/// `SPHardwareDataType[0]` 中与本模块相关的字段。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HardwareFacts {
    pub machine_name: Option<String>,
    pub machine_model: Option<String>,
    pub model_number: Option<String>,
    pub chip_type: Option<String>,
    pub boot_rom_version: Option<String>,
    pub os_loader_version: Option<String>,
    pub serial_number: Option<String>,
}

impl HardwareFacts {
    /// 机型展示文案：优先「名称（型号）」，退化到可用字段。
    fn display_model(&self) -> Option<String> {
        match (&self.machine_name, &self.machine_model) {
            (Some(name), Some(code)) => Some(format!("{name} ({code})")),
            (Some(name), None) => Some(name.clone()),
            (None, Some(code)) => Some(code.clone()),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IoregFacts {
    pub model: Option<String>,
    pub target_type: Option<String>,
    pub serial: Option<String>,
}

pub fn parse_hardware_value(value: &Value) -> Option<HardwareFacts> {
    let first = value.get("SPHardwareDataType")?.as_array()?.first()?;
    Some(HardwareFacts {
        machine_name: text(first, "machine_name"),
        machine_model: text(first, "machine_model"),
        model_number: text(first, "model_number"),
        chip_type: text(first, "chip_type"),
        boot_rom_version: text(first, "boot_rom_version"),
        os_loader_version: text(first, "os_loader_version"),
        serial_number: text(first, "serial_number"),
    })
}

pub fn build_hardware_info(
    facts: &HardwareFacts,
    ioreg: &IoregFacts,
    cpu: &CpuFacts,
) -> HardwareInfo {
    let serial = facts.serial_number.clone().or_else(|| ioreg.serial.clone());

    HardwareInfo {
        computer: Some(ComputerInfo {
            manufacturer: Some(MANUFACTURER.to_string()),
            model: facts.display_model(),
            serial: serial.clone(),
        }),
        baseboard: Some(BaseboardInfo {
            manufacturer: Some(MANUFACTURER.to_string()),
            product: ioreg.model.clone().or_else(|| facts.machine_model.clone()),
            version: ioreg
                .target_type
                .clone()
                .or_else(|| facts.model_number.clone()),
            serial,
        }),
        bios: Some(BiosInfo {
            vendor: Some(MANUFACTURER.to_string()),
            version: facts
                .boot_rom_version
                .clone()
                .or_else(|| facts.os_loader_version.clone()),
            release_date: None,
        }),
        cpu: Some(CpuInfo {
            name: facts.chip_type.clone(),
            vendor: None,
            physical_cores: cpu.physical_cores,
            logical_cores: cpu.logical_cores,
            base_frequency_mhz: cpu.base_frequency_mhz,
            ..CpuInfo::default()
        }),
    }
}

/// 解析 `ioreg` 文本中的 `model` / `target-type` / `IOPlatformSerialNumber`。
pub fn parse_ioreg(text: &str) -> IoregFacts {
    let mut facts = IoregFacts::default();
    for line in text.lines() {
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let Some(value) = parse_ioreg_value(raw) else {
            continue;
        };
        match key {
            "model" if facts.model.is_none() => facts.model = Some(value),
            "target-type" if facts.target_type.is_none() => facts.target_type = Some(value),
            "IOPlatformSerialNumber" if facts.serial.is_none() => facts.serial = Some(value),
            _ => {}
        }
    }
    facts
}

fn parse_ioreg_value(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('<')
        .and_then(|value| value.strip_suffix('>'))
        .unwrap_or(raw)
        .trim();

    if let Some(start) = raw.find('"') {
        let rest = &raw[start + 1..];
        let end = rest.find('"')?;
        let value = rest[..end].trim();
        return (!value.is_empty()).then(|| value.to_string());
    }

    let value = raw.trim_matches('"').trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && *text != "None")
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn facts() -> HardwareFacts {
        HardwareFacts {
            machine_name: Some("Mac mini".to_string()),
            machine_model: Some("Mac16,10".to_string()),
            model_number: Some("MU9D3CH/A".to_string()),
            chip_type: Some("Apple M4".to_string()),
            boot_rom_version: Some("20457.41.3".to_string()),
            os_loader_version: Some("20457.41.4".to_string()),
            serial_number: Some("H200HDC9CD".to_string()),
        }
    }

    const IOREG_SAMPLE: &str = r#"+-o J773gAP  <class IOPlatformExpertDevice, id 0x10000028d>
    {
      "target-type" = <"J773g">
      "model" = <"Mac16,10">
      "IOPlatformSerialNumber" = "H200HDC9CD"
    }"#;

    #[test]
    fn parses_hardware_json() {
        let value = json!({
            "SPHardwareDataType": [{
                "_name": "hardware_overview",
                "boot_rom_version": "20457.41.3",
                "chip_type": "Apple M4",
                "machine_model": "Mac16,10",
                "machine_name": "Mac mini",
                "model_number": "MU9D3CH/A",
                "number_processors": "proc 10:0:4:6",
                "os_loader_version": "20457.41.3",
                "physical_memory": "16 GB",
                "serial_number": "H200HDC9CD"
            }]
        });

        let parsed = parse_hardware_value(&value).expect("hardware facts");
        assert_eq!(parsed.machine_name.as_deref(), Some("Mac mini"));
        assert_eq!(parsed.machine_model.as_deref(), Some("Mac16,10"));
        assert_eq!(parsed.chip_type.as_deref(), Some("Apple M4"));
        assert_eq!(parsed.serial_number.as_deref(), Some("H200HDC9CD"));
    }

    #[test]
    fn missing_payload_returns_none() {
        assert!(parse_hardware_value(&json!({})).is_none());
        assert!(parse_hardware_value(&json!({ "SPHardwareDataType": [] })).is_none());
    }

    #[test]
    fn parses_ioreg_model_and_target_type() {
        let parsed = parse_ioreg(IOREG_SAMPLE);
        assert_eq!(parsed.model.as_deref(), Some("Mac16,10"));
        assert_eq!(parsed.target_type.as_deref(), Some("J773g"));
        assert_eq!(parsed.serial.as_deref(), Some("H200HDC9CD"));
    }

    #[test]
    fn builds_apple_silicon_hardware() {
        let ioreg = parse_ioreg(IOREG_SAMPLE);
        let cpu = CpuFacts {
            physical_cores: Some(10),
            logical_cores: Some(10),
            base_frequency_mhz: Some(4400),
        };
        let info = build_hardware_info(&facts(), &ioreg, &cpu);

        let computer = info.computer.expect("computer");
        assert_eq!(computer.manufacturer.as_deref(), Some("Apple Inc."));
        assert_eq!(computer.model.as_deref(), Some("Mac mini (Mac16,10)"));
        assert_eq!(computer.serial.as_deref(), Some("H200HDC9CD"));

        let baseboard = info.baseboard.expect("baseboard");
        assert_eq!(baseboard.product.as_deref(), Some("Mac16,10"));
        assert_eq!(baseboard.version.as_deref(), Some("J773g"));
        assert_eq!(baseboard.serial.as_deref(), Some("H200HDC9CD"));

        let bios = info.bios.expect("bios");
        assert_eq!(bios.vendor.as_deref(), Some("Apple Inc."));
        assert_eq!(bios.version.as_deref(), Some("20457.41.3"));

        let cpu = info.cpu.expect("cpu");
        assert_eq!(cpu.name.as_deref(), Some("Apple M4"));
        assert_eq!(cpu.physical_cores, Some(10));
        assert_eq!(cpu.logical_cores, Some(10));
        assert_eq!(cpu.base_frequency_mhz, Some(4400));
    }

    #[test]
    fn falls_back_to_model_number_when_ioreg_is_empty() {
        let info = build_hardware_info(&facts(), &IoregFacts::default(), &CpuFacts::default());
        let baseboard = info.baseboard.expect("baseboard");
        assert_eq!(baseboard.product.as_deref(), Some("Mac16,10"));
        assert_eq!(baseboard.version.as_deref(), Some("MU9D3CH/A"));
    }
}
