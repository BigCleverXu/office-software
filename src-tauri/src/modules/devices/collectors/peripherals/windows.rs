//! Windows 外设采集。
//!
//! 数据源优先级：
//! 1. SetupAPI 枚举在场 PnP 设备，过滤出鼠标、键盘、HID、USB、蓝牙、音频、显示器
//!    等外接外设，并读取经典蓝牙电量与 Class of Device；
//! 2. SetupAPI 失败或返回空时，降级到 `Get-PnpDevice` PowerShell 扫描；
//! 3. 已识别为蓝牙的设备再用 `btleplug` 读取 GATT 电量（`0x180F` / `0x2A19`）。

use std::time::Duration;

use btleplug::api::{Central as _, Manager as _, Peripheral as _, ScanFilter};
use btleplug::platform::{Manager, Peripheral};
use windows::core::{Owned, GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDevicePropertyW,
    SetupDiGetDeviceRegistryPropertyW, DIGCF_ALLCLASSES, DIGCF_PRESENT, HDEVINFO,
    SETUP_DI_REGISTRY_PROPERTY, SPDRP_CLASS, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_MFG,
    SP_DEVINFO_DATA,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_Class, DEVPKEY_Device_FriendlyName, DEVPKEY_Device_InstanceId,
    DEVPKEY_Device_Manufacturer, DEVPROPTYPE, DEVPROP_MASK_TYPE, DEVPROP_TYPE_BOOLEAN,
    DEVPROP_TYPE_STRING, DEVPROP_TYPE_UINT32,
};
use windows::Win32::Foundation::DEVPROPKEY;

use super::super::Section;
use super::razer;
use super::windows_mapping::{self, BleBattery, PnPDeviceRecord};
use super::PeripheralScan;

/// 经典蓝牙电量属性 `{104EA319-6EE2-4701-BD47-8DDBF425BBE5}` PID 2。
const CLASSIC_BT_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};

/// 设备是否连接属性 `{83DA6326-97A6-4088-9453-A1923F573B29}` PID 15。
const IS_CONNECTED: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29),
    pid: 15,
};

/// 蓝牙 Class of Device `{2BD67D8B-8BEB-48D5-87E0-6CDA3428040A}` PID 4。
const BLUETOOTH_CLASS_OF_DEVICE: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
    pid: 4,
};

const BLE_BATTERY_SERVICE: u16 = 0x180F;
const BLE_BATTERY_LEVEL: u16 = 0x2A19;

/// 把 16 位蓝牙 SIG 短 UUID 展开为标准基础 UUID
/// （`0000xxxx-0000-1000-8000-00805F9B34FB`）。
fn bluetooth_uuid16(value: u16) -> uuid::Uuid {
    uuid::Uuid::from_u128(0x0000_0000_0000_1000_8000_0080_5F9B_34FB | ((value as u128) << 96))
}
const BLE_SCAN_TIMEOUT: Duration = Duration::from_millis(1500);
const BLE_DEVICE_TIMEOUT: Duration = Duration::from_secs(6);
const BLE_MAX_CANDIDATES: usize = 8;

const POWERSHELL_SCAN: &str = r#"$ErrorActionPreference = 'Stop';
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8;
Get-PnpDevice -PresentOnly |
  Where-Object { $_.Class -in @('Mouse','Keyboard','HIDClass','USB','USBDevice','Bluetooth','AudioEndpoint','Monitor','Display','Media','Image','Printer') } |
  Select-Object FriendlyName,Class,InstanceId |
  ConvertTo-Json -Compress"#;

pub fn collect() -> Section<PeripheralScan> {
    let mut warnings = Vec::new();

    let records = match enumerate_setupapi() {
        Ok(records) if !records.is_empty() => records,
        Ok(_) => {
            warnings.push("SetupAPI 未返回外设，已降级为 PowerShell 扫描".to_string());
            match fallback_powershell(&mut warnings) {
                Some(records) => records,
                None => {
                    return Section {
                        data: None,
                        failed: true,
                        warnings,
                    }
                }
            }
        }
        Err(error) => {
            warnings.push(format!(
                "SetupAPI 枚举失败（{error}），已降级为 PowerShell 扫描"
            ));
            match fallback_powershell(&mut warnings) {
                Some(records) => records,
                None => {
                    return Section {
                        data: None,
                        failed: true,
                        warnings,
                    }
                }
            }
        }
    };

    let mut scan = windows_mapping::build_scan(&records);

    // 仅对已识别的蓝牙设备做 BLE 电量补采，避免连接无关设备。
    let mut candidates: Vec<String> = scan
        .devices
        .iter()
        .filter(|device| device.connection.kind == "bluetooth")
        .map(|device| device.name.trim().to_lowercase())
        .filter(|name| !name.is_empty())
        .collect();
    candidates.sort();
    candidates.dedup();
    candidates.truncate(BLE_MAX_CANDIDATES);

    if !candidates.is_empty() {
        match collect_ble_batteries(&candidates) {
            Ok((readings, failures)) => {
                windows_mapping::apply_ble_batteries(&mut scan, &readings);
                if failures > 0 {
                    warnings.push(format!("{failures} 个 BLE 设备电量读取失败，已跳过"));
                }
            }
            Err(error) => warnings.push(format!("BLE 电量读取不可用：{error}")),
        }
    }

    // Razer 2.4G 鼠标电量是增强数据源：失败只降级或附加告警，不影响其他设备。
    warnings.extend(razer::collect(&mut scan));

    Section {
        data: Some(scan),
        failed: false,
        warnings,
    }
}

fn fallback_powershell(warnings: &mut Vec<String>) -> Option<Vec<PnPDeviceRecord>> {
    match enumerate_powershell() {
        Ok(records) => Some(records),
        Err(error) => {
            warnings.push(format!("PowerShell 兜底扫描失败：{error}"));
            None
        }
    }
}

// ---------------------------------------------------------------- SetupAPI

fn enumerate_setupapi() -> Result<Vec<PnPDeviceRecord>, String> {
    unsafe {
        let device_set = Owned::new(
            SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES)
                .map_err(|error| format!("SetupDiGetClassDevsW 失败：{error}"))?,
        );

        let mut records = Vec::new();
        let mut index = 0u32;
        loop {
            let mut device_info = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            // 枚举结束（ERROR_NO_MORE_ITEMS）与句柄异常都终止循环。
            if SetupDiEnumDeviceInfo(*device_set, index, &mut device_info).is_err() {
                break;
            }
            index += 1;

            let instance_id =
                read_property_string(*device_set, &device_info, &DEVPKEY_Device_InstanceId)
                    .unwrap_or_default();
            if instance_id.is_empty() {
                continue;
            }

            let class = read_registry_string(*device_set, &device_info, SPDRP_CLASS)
                .or_else(|| read_property_string(*device_set, &device_info, &DEVPKEY_Device_Class));
            let friendly_name = read_registry_string(*device_set, &device_info, SPDRP_FRIENDLYNAME)
                .or_else(|| {
                    read_property_string(*device_set, &device_info, &DEVPKEY_Device_FriendlyName)
                })
                .or_else(|| read_registry_string(*device_set, &device_info, SPDRP_DEVICEDESC));
            let manufacturer =
                read_registry_string(*device_set, &device_info, SPDRP_MFG).or_else(|| {
                    read_property_string(*device_set, &device_info, &DEVPKEY_Device_Manufacturer)
                });
            let connected = read_property_bool(*device_set, &device_info, &IS_CONNECTED);

            let instance_lower = instance_id.to_lowercase();
            let class_lower = class.as_deref().unwrap_or("").to_lowercase();
            let is_bluetooth = class_lower == "bluetooth"
                || instance_lower.starts_with("bthenum\\")
                || instance_lower.starts_with("bthle\\");
            let (classic_battery, class_of_device) = if is_bluetooth {
                let battery = read_property_bytes(*device_set, &device_info, &CLASSIC_BT_BATTERY)
                    .and_then(|(_, bytes)| windows_mapping::parse_classic_battery(&bytes));
                let cod = read_property_u32(*device_set, &device_info, &BLUETOOTH_CLASS_OF_DEVICE);
                (battery, cod)
            } else {
                (None, None)
            };

            records.push(PnPDeviceRecord {
                friendly_name,
                class,
                manufacturer,
                instance_id,
                connected,
                classic_battery,
                class_of_device,
            });
        }

        Ok(records)
    }
}

unsafe fn read_property_bytes(
    device_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut kind = DEVPROPTYPE::default();
    let mut required = 0u32;
    // 首次调用只取所需字节数；缓冲区不足会返回错误，但 required 已写入。
    let _ = SetupDiGetDevicePropertyW(
        device_set,
        device_info,
        key,
        &mut kind,
        None,
        Some(&mut required),
        0,
    );
    if required == 0 || required > 8192 {
        return None;
    }

    let mut buffer = vec![0u8; required as usize];
    SetupDiGetDevicePropertyW(
        device_set,
        device_info,
        key,
        &mut kind,
        Some(buffer.as_mut_slice()),
        Some(&mut required),
        0,
    )
    .ok()?;
    Some((kind, buffer))
}

unsafe fn read_property_string(
    device_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<String> {
    let (kind, bytes) = read_property_bytes(device_set, device_info, key)?;
    if kind.0 & DEVPROP_MASK_TYPE != DEVPROP_TYPE_STRING.0 {
        return None;
    }
    utf16_string(&bytes)
}

unsafe fn read_property_bool(
    device_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<bool> {
    let (kind, bytes) = read_property_bytes(device_set, device_info, key)?;
    if kind == DEVPROP_TYPE_BOOLEAN {
        return bytes.first().map(|value| *value != 0);
    }
    if kind == DEVPROP_TYPE_UINT32 {
        let raw: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
        return Some(u32::from_le_bytes(raw) != 0);
    }
    None
}

unsafe fn read_property_u32(
    device_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
) -> Option<u32> {
    let (kind, bytes) = read_property_bytes(device_set, device_info, key)?;
    if kind != DEVPROP_TYPE_UINT32 {
        return None;
    }
    let raw: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(raw))
}

unsafe fn read_registry_string(
    device_set: HDEVINFO,
    device_info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
    let mut required = 0u32;
    let _ = SetupDiGetDeviceRegistryPropertyW(
        device_set,
        device_info,
        property,
        None,
        None,
        Some(&mut required),
    );
    if required == 0 || required > 8192 {
        return None;
    }

    let mut buffer = vec![0u8; required as usize];
    SetupDiGetDeviceRegistryPropertyW(
        device_set,
        device_info,
        property,
        None,
        Some(buffer.as_mut_slice()),
        Some(&mut required),
    )
    .ok()?;
    utf16_string(&buffer)
}

/// 把以 UTF-16LE 存储、双字节对齐的字符串缓冲区转成 `String`。
fn utf16_string(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    if units.is_empty() {
        return None;
    }
    let text = String::from_utf16_lossy(&units).trim().to_string();
    (!text.is_empty()).then_some(text)
}

// ---------------------------------------------------------------- PowerShell 兜底

fn enumerate_powershell() -> Result<Vec<PnPDeviceRecord>, String> {
    let output = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            POWERSHELL_SCAN,
        ])
        .output()
        .map_err(|error| format!("启动 PowerShell 失败：{error}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "PowerShell 退出状态异常".to_string()
        } else {
            stderr
        });
    }

    Ok(windows_mapping::parse_powershell_json(
        &String::from_utf8_lossy(&output.stdout),
    ))
}

// ---------------------------------------------------------------- BLE 电量

fn collect_ble_batteries(candidates: &[String]) -> Result<(Vec<BleBattery>, usize), String> {
    // 采集入口运行在 spawn_blocking 线程上，这里单独创建运行时，避免依赖调用方。
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("创建 BLE 运行时失败：{error}"))?;
    runtime.block_on(scan_ble_batteries(candidates))
}

async fn scan_ble_batteries(candidates: &[String]) -> Result<(Vec<BleBattery>, usize), String> {
    let manager = Manager::new()
        .await
        .map_err(|error| format!("初始化蓝牙管理器失败：{error}"))?;
    let adapters = manager
        .adapters()
        .await
        .map_err(|error| format!("枚举蓝牙适配器失败：{error}"))?;
    let Some(adapter) = adapters.into_iter().next() else {
        return Err("未找到蓝牙适配器".to_string());
    };

    adapter
        .start_scan(ScanFilter::default())
        .await
        .map_err(|error| format!("启动 BLE 扫描失败：{error}"))?;
    tokio::time::sleep(BLE_SCAN_TIMEOUT).await;

    let peripherals = adapter
        .peripherals()
        .await
        .map_err(|error| format!("读取 BLE 设备列表失败：{error}"))?;

    let mut readings = Vec::new();
    let mut failures = 0usize;

    for peripheral in peripherals {
        let name = match peripheral.properties().await {
            Ok(Some(properties)) => properties.local_name.unwrap_or_default(),
            _ => String::new(),
        };
        let name = name.trim().to_string();
        if name.is_empty()
            || !candidates
                .iter()
                .any(|candidate| candidate == &name.to_lowercase())
        {
            continue;
        }

        match tokio::time::timeout(BLE_DEVICE_TIMEOUT, read_battery(&peripheral)).await {
            Ok(Ok(Some(percent))) => readings.push(BleBattery { name, percent }),
            _ => failures += 1,
        }
    }

    let _ = adapter.stop_scan().await;
    Ok((readings, failures))
}

async fn read_battery(peripheral: &Peripheral) -> Result<Option<f64>, btleplug::Error> {
    peripheral.connect().await?;
    let result = read_battery_connected(peripheral).await;
    let _ = peripheral.disconnect().await;
    result
}

async fn read_battery_connected(peripheral: &Peripheral) -> Result<Option<f64>, btleplug::Error> {
    let service_uuid = bluetooth_uuid16(BLE_BATTERY_SERVICE);
    let level = bluetooth_uuid16(BLE_BATTERY_LEVEL);

    let mut characteristics = peripheral.characteristics();
    if !characteristics
        .iter()
        .any(|characteristic| characteristic.uuid == level)
    {
        peripheral.discover_services().await?;
        characteristics = peripheral.characteristics();
    }

    // 先确认 Battery Service（0x180F）存在，再读取 Battery Level（0x2A19）。
    if !peripheral
        .services()
        .iter()
        .any(|service| service.uuid == service_uuid)
    {
        return Ok(None);
    }

    let Some(characteristic) = characteristics
        .into_iter()
        .find(|characteristic| characteristic.uuid == level)
    else {
        return Ok(None);
    };

    let bytes = peripheral.read(&characteristic).await?;
    Ok(windows_mapping::parse_ble_battery(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "需要本机连接蓝牙耳机，手动执行：cargo test real_scan -- --ignored --nocapture"]
    fn real_scan_reports_bluetooth_battery() {
        let records = enumerate_setupapi().expect("枚举 SetupAPI");
        let scan = windows_mapping::build_scan(&records);
        for device in &scan.devices {
            println!(
                "{} | {} | {:?}% | {:?}",
                device.name,
                device.connection.kind,
                device.battery.as_ref().and_then(|b| b.percent),
                device.battery.as_ref().map(|b| b.source.as_str())
            );
        }
        let Some(headset) = scan
            .devices
            .iter()
            .find(|device| device.name.to_lowercase().contains("freebuds"))
        else {
            println!("本机未连接 FreeBuds，跳过电量断言");
            return;
        };
        let percent = headset.battery.as_ref().and_then(|b| b.percent);
        println!("FreeBuds 电量：{percent:?}");
        assert!(percent.is_some(), "已连接的 FreeBuds 应读到电量");
        assert_eq!(headset.name, "HUAWEI FreeBuds Pro");
    }
}
