use crate::models::{local_clock_seconds, now_ms};
use crate::state::AppState;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Command;
use tauri::{AppHandle, Emitter, State};

pub const DEVICE_WARNING_MAC_VOLUME: &str =
    "macOS 不支持单独调节每个输出设备的音量，仅可调节系统主音量";
pub const DEVICE_WARNING_MAC_POINTER: &str = "macOS 的指针速度设置可能需要重新登录后才会生效";
pub const DEVICE_WARNING_UNSUPPORTED: &str = "当前平台暂不支持设备管理";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceBattery {
    pub percent: Option<f64>,
    pub charging: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub connection: String,
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub connected: bool,
    pub battery: Option<DeviceBattery>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub volume: Option<f64>,
    pub muted: bool,
    pub controllable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSnapshot {
    pub master_volume: Option<f64>,
    pub master_muted: bool,
    pub outputs: Vec<AudioOutputDevice>,
    pub per_device_supported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointerSnapshot {
    pub speed: Option<f64>,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub supported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSnapshot {
    pub platform: String,
    pub supported: bool,
    pub status: String,
    pub devices: Vec<DeviceInfo>,
    pub hidden_device_count: i64,
    pub audio: AudioSnapshot,
    pub pointer: PointerSnapshot,
    pub warnings: Vec<String>,
    pub updated_at: Option<i64>,
    pub updated_at_label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceState {
    pub snapshot: DeviceSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionResult {
    pub ok: bool,
    pub error: Option<String>,
    pub snapshot: DeviceSnapshot,
}

fn empty_audio() -> AudioSnapshot {
    AudioSnapshot {
        master_volume: None,
        master_muted: false,
        outputs: Vec::new(),
        per_device_supported: false,
    }
}

fn empty_pointer() -> PointerSnapshot {
    PointerSnapshot {
        speed: None,
        min: 1.0,
        max: 20.0,
        step: 1.0,
        supported: false,
    }
}

fn empty_snapshot(platform: &str) -> DeviceSnapshot {
    DeviceSnapshot {
        platform: platform.to_string(),
        supported: true,
        status: "loading".to_string(),
        devices: Vec::new(),
        hidden_device_count: 0,
        audio: empty_audio(),
        pointer: empty_pointer(),
        warnings: Vec::new(),
        updated_at: None,
        updated_at_label: None,
    }
}

fn platform_id() -> String {
    crate::state::platform_id()
}

fn clamp_volume(value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    Some(value.round().clamp(0.0, 100.0))
}

fn kind_of(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.contains("keyboard") || lower.contains("键盘") {
        "keyboard"
    } else if lower.contains("mouse") || lower.contains("鼠标") {
        "mouse"
    } else if lower.contains("airpods") || lower.contains("headset") || lower.contains("耳机") {
        "headset"
    } else if lower.contains("speaker") || lower.contains("audio") || lower.contains("音箱") {
        "speaker"
    } else if lower.contains("display") || lower.contains("monitor") {
        "display"
    } else if lower.contains("gamepad") || lower.contains("controller") {
        "gamepad"
    } else {
        "other"
    }
}

fn parse_battery(value: &Value) -> Option<DeviceBattery> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    let percent = text
        .trim()
        .trim_end_matches('%')
        .parse::<f64>()
        .ok()
        .filter(|value| (0.0..=100.0).contains(value));
    Some(DeviceBattery {
        percent,
        charging: text.to_lowercase().contains("charging"),
    })
}

fn walk_devices(value: &Value, connection: &str, out: &mut Vec<DeviceInfo>, hidden: &mut i64) {
    match value {
        Value::Object(record) => {
            let name = record
                .get("_name")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if !name.is_empty() {
                let battery = record
                    .iter()
                    .find(|(key, _)| key.starts_with("device_batteryLevel"))
                    .and_then(|(_, value)| parse_battery(value));
                let kind = kind_of(name);
                out.push(DeviceInfo {
                    id: record
                        .get("device_address")
                        .and_then(|value| value.as_str())
                        .or_else(|| {
                            record
                                .get("spusb_device_serial_num")
                                .and_then(|value| value.as_str())
                        })
                        .unwrap_or(name)
                        .to_string(),
                    name: name.to_string(),
                    kind: kind.to_string(),
                    connection: if kind == "display" {
                        "builtin".to_string()
                    } else {
                        connection.to_string()
                    },
                    vendor: record
                        .get("device_vendor")
                        .and_then(|value| value.as_str())
                        .map(str::to_string),
                    model: record
                        .get("device_model")
                        .and_then(|value| value.as_str())
                        .map(str::to_string),
                    connected: record
                        .get("device_connected")
                        .and_then(|value| value.as_str())
                        .map(|value| value.eq_ignore_ascii_case("attrib_Yes"))
                        .unwrap_or(true),
                    battery,
                });
            } else if record.keys().any(|key| key.contains("device")) {
                *hidden += 1;
            }
            for child in record.values() {
                walk_devices(child, connection, out, hidden);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_devices(item, connection, out, hidden);
            }
        }
        _ => {}
    }
}

fn run_command(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(target_os = "macos")]
fn scan_macos() -> (
    Vec<DeviceInfo>,
    i64,
    Vec<String>,
    AudioSnapshot,
    PointerSnapshot,
) {
    let mut devices = Vec::new();
    let mut hidden = 0i64;
    let mut warnings = Vec::new();
    for (data_type, connection, warning) in [
        ("SPBluetoothDataType", "bluetooth", "读取蓝牙设备失败"),
        ("SPUSBDataType", "usb", "读取 USB 设备失败"),
        ("SPDisplaysDataType", "display", "读取显示器列表失败"),
    ] {
        match run_command("system_profiler", &[data_type, "-json"]) {
            Some(text) => match serde_json::from_str::<Value>(&text) {
                Ok(value) => walk_devices(&value, connection, &mut devices, &mut hidden),
                Err(_) => warnings.push(warning.to_string()),
            },
            None => warnings.push(warning.to_string()),
        }
    }
    let mut seen = std::collections::HashSet::new();
    devices.retain(|device| seen.insert(device.name.clone()));
    let settings = run_command("osascript", &["-e", "get volume settings"]);
    let mut audio = empty_audio();
    if let Some(text) = settings {
        for part in text.split(',') {
            let part = part.trim();
            if let Some(value) = part.strip_prefix("output volume:") {
                audio.master_volume = value.trim().parse::<f64>().ok();
            } else if let Some(value) = part.strip_prefix("output muted:") {
                audio.master_muted = value.trim() == "true";
            }
        }
    } else {
        warnings.push("音频状态读取失败".to_string());
    }
    if let Some(text) = run_command("system_profiler", &["SPAudioDataType", "-json"]) {
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            let mut names = Vec::new();
            collect_audio_names(&value, &mut names);
            let mut seen = std::collections::HashSet::new();
            for name in names {
                if !seen.insert(name.clone()) {
                    continue;
                }
                audio.outputs.push(AudioOutputDevice {
                    id: name.clone(),
                    name: name.clone(),
                    is_default: audio.outputs.is_empty(),
                    volume: None,
                    muted: false,
                    controllable: false,
                });
            }
        }
    }
    audio.per_device_supported = false;
    if !audio.outputs.is_empty() {
        warnings.push(DEVICE_WARNING_MAC_VOLUME.to_string());
    }
    let pointer_value = run_command("defaults", &["read", "-g", "com.apple.mouse.scaling"])
        .and_then(|text| text.trim().parse::<f64>().ok());
    let pointer = PointerSnapshot {
        speed: pointer_value.map(|value| (value * 100.0).round() / 100.0),
        min: 0.0,
        max: 3.0,
        step: 0.01,
        supported: true,
    };
    (devices, hidden, warnings, audio, pointer)
}

#[cfg(target_os = "macos")]
fn collect_audio_names(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::Object(record) => {
            if let Some(name) = record.get("_name").and_then(|value| value.as_str()) {
                let lower = name.to_lowercase();
                if lower.contains("speaker") || lower.contains("output") || lower.contains("audio")
                {
                    names.push(name.to_string());
                }
            }
            for child in record.values() {
                collect_audio_names(child, names);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_audio_names(item, names);
            }
        }
        _ => {}
    }
}

#[cfg(target_os = "windows")]
fn scan_windows() -> (
    Vec<DeviceInfo>,
    i64,
    Vec<String>,
    AudioSnapshot,
    PointerSnapshot,
) {
    let script = "Get-PnpDevice -PresentOnly | Where-Object { $_.Class -in @('Mouse','Keyboard','AudioEndpoint','Bluetooth','USB') } | Select-Object FriendlyName,Class,InstanceId | ConvertTo-Json -Compress";
    let mut devices = Vec::new();
    let mut warnings = Vec::new();
    if let Some(text) = run_command("powershell", &["-NoProfile", "-Command", script]) {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&text) {
            for item in items {
                let name = item
                    .get("FriendlyName")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let class = item
                    .get("Class")
                    .and_then(|value| value.as_str())
                    .unwrap_or("");
                devices.push(DeviceInfo {
                    id: item
                        .get("InstanceId")
                        .and_then(|value| value.as_str())
                        .unwrap_or(name)
                        .to_string(),
                    name: name.to_string(),
                    kind: kind_of(&format!("{name} {class}")).to_string(),
                    connection: if class == "Bluetooth" {
                        "bluetooth"
                    } else {
                        "usb"
                    }
                    .to_string(),
                    vendor: None,
                    model: Some(class.to_string()),
                    connected: true,
                    battery: None,
                });
            }
        }
    } else {
        warnings.push("设备列表读取失败".to_string());
    }
    let audio = empty_audio();
    let pointer = PointerSnapshot {
        speed: None,
        min: 1.0,
        max: 20.0,
        step: 1.0,
        supported: true,
    };
    (devices, 0, warnings, audio, pointer)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn scan_unsupported() -> (
    Vec<DeviceInfo>,
    i64,
    Vec<String>,
    AudioSnapshot,
    PointerSnapshot,
) {
    (
        Vec::new(),
        0,
        vec![DEVICE_WARNING_UNSUPPORTED.to_string()],
        empty_audio(),
        empty_pointer(),
    )
}

pub struct DeviceService {
    snapshot: Mutex<DeviceSnapshot>,
}

impl DeviceService {
    pub fn new() -> Self {
        let platform = platform_id();
        let mut snapshot = empty_snapshot(&platform);
        if platform != "darwin" && platform != "win32" {
            snapshot.supported = false;
            snapshot.status = "partial".to_string();
            snapshot.warnings = vec![DEVICE_WARNING_UNSUPPORTED.to_string()];
        }
        Self {
            snapshot: Mutex::new(snapshot),
        }
    }

    pub fn state(&self) -> DeviceState {
        DeviceState {
            snapshot: self.snapshot.lock().clone(),
        }
    }

    pub fn refresh(&self) -> DeviceSnapshot {
        let platform = platform_id();
        #[cfg(target_os = "macos")]
        let (devices, hidden, mut warnings, audio, pointer) = scan_macos();
        #[cfg(target_os = "windows")]
        let (devices, hidden, mut warnings, audio, pointer) = scan_windows();
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let (devices, hidden, mut warnings, audio, pointer) = scan_unsupported();
        if platform == "darwin" {
            warnings.push(DEVICE_WARNING_MAC_POINTER.to_string());
        }
        warnings.sort();
        warnings.dedup();
        let status = if devices.is_empty() && audio.master_volume.is_none() {
            "partial"
        } else {
            "ready"
        };
        let snapshot = DeviceSnapshot {
            platform,
            supported: true,
            status: status.to_string(),
            devices,
            hidden_device_count: hidden,
            audio,
            pointer,
            warnings,
            updated_at: Some(now_ms()),
            updated_at_label: local_clock_seconds(now_ms()),
        };
        *self.snapshot.lock() = snapshot.clone();
        snapshot
    }

    fn action_ok(&self) -> DeviceActionResult {
        DeviceActionResult {
            ok: true,
            error: None,
            snapshot: self.refresh(),
        }
    }

    fn action_error(&self, error: &str) -> DeviceActionResult {
        DeviceActionResult {
            ok: false,
            error: Some(error.to_string()),
            snapshot: self.state().snapshot,
        }
    }

    pub fn set_master_volume(&self, volume: f64) -> DeviceActionResult {
        let Some(value) = clamp_volume(volume) else {
            return self.action_error("音量参数无效");
        };
        #[cfg(target_os = "macos")]
        {
            if run_command(
                "osascript",
                &["-e", &format!("set volume output volume {}", value as i64)],
            )
            .is_none()
            {
                return self.action_error("设置主音量失败");
            }
            self.action_ok()
        }
        #[cfg(target_os = "windows")]
        {
            let script = format!(
                "$obj = New-Object -ComObject WScript.Shell; 1..50 | ForEach-Object {{ $obj.SendKeys([char]174) }}; 1..{} | ForEach-Object {{ $obj.SendKeys([char]175) }}",
                (value / 2.0) as i64
            );
            let _ = run_command("powershell", &["-NoProfile", "-Command", &script]);
            return self.action_ok();
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        self.action_error(DEVICE_WARNING_UNSUPPORTED)
    }

    pub fn set_muted(&self, muted: bool) -> DeviceActionResult {
        #[cfg(target_os = "macos")]
        {
            if run_command(
                "osascript",
                &["-e", &format!("set volume output muted {}", muted)],
            )
            .is_none()
            {
                return self.action_error("设置静音状态失败");
            }
            self.action_ok()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = muted;
            self.action_error("当前平台暂不支持静音控制")
        }
    }

    pub fn set_pointer_speed(&self, speed: f64) -> DeviceActionResult {
        if !speed.is_finite() || speed <= 0.0 {
            return self.action_error("指针速度参数无效");
        }
        #[cfg(target_os = "macos")]
        {
            let value = speed.clamp(0.0, 3.0);
            if run_command(
                "defaults",
                &[
                    "write",
                    "-g",
                    "com.apple.mouse.scaling",
                    &format!("{value:.2}"),
                ],
            )
            .is_none()
            {
                return self.action_error("设置指针速度失败");
            }
            self.action_ok()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = speed;
            self.action_error("当前平台暂不支持指针速度调节")
        }
    }

    pub fn reset(&self) -> DeviceActionResult {
        #[cfg(target_os = "macos")]
        {
            let _ = run_command("osascript", &["-e", "set volume output volume 50"]);
            let _ = run_command("osascript", &["-e", "set volume output muted false"]);
            let _ = run_command(
                "defaults",
                &["write", "-g", "com.apple.mouse.scaling", "1.0"],
            );
            self.action_ok()
        }
        #[cfg(not(target_os = "macos"))]
        self.action_error("当前平台暂不支持一键还原")
    }

    pub fn set_output_volume(&self, _id: &str, _volume: f64) -> DeviceActionResult {
        self.action_error("macOS 不支持单独调节输出设备音量")
    }
}

#[tauri::command]
pub fn devices_get_state(state: State<'_, AppState>) -> DeviceState {
    state.devices.state()
}

#[tauri::command]
pub async fn devices_refresh(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DeviceState, String> {
    let service = state.devices.clone();
    let snapshot = tauri::async_runtime::spawn_blocking(move || service.refresh())
        .await
        .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: snapshot.clone(),
        },
    );
    Ok(DeviceState { snapshot })
}

#[tauri::command]
pub async fn devices_set_master_volume(
    app: AppHandle,
    state: State<'_, AppState>,
    volume: f64,
) -> Result<DeviceActionResult, String> {
    let service = state.devices.clone();
    let result = tauri::async_runtime::spawn_blocking(move || service.set_master_volume(volume))
        .await
        .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: result.snapshot.clone(),
        },
    );
    Ok(result)
}

#[tauri::command]
pub async fn devices_set_output_volume(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    volume: f64,
) -> Result<DeviceActionResult, String> {
    let service = state.devices.clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || service.set_output_volume(&id, volume))
            .await
            .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: result.snapshot.clone(),
        },
    );
    Ok(result)
}

#[tauri::command]
pub async fn devices_set_muted(
    app: AppHandle,
    state: State<'_, AppState>,
    muted: bool,
) -> Result<DeviceActionResult, String> {
    let service = state.devices.clone();
    let result = tauri::async_runtime::spawn_blocking(move || service.set_muted(muted))
        .await
        .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: result.snapshot.clone(),
        },
    );
    Ok(result)
}

#[tauri::command]
pub async fn devices_set_pointer_speed(
    app: AppHandle,
    state: State<'_, AppState>,
    speed: f64,
) -> Result<DeviceActionResult, String> {
    let service = state.devices.clone();
    let result = tauri::async_runtime::spawn_blocking(move || service.set_pointer_speed(speed))
        .await
        .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: result.snapshot.clone(),
        },
    );
    Ok(result)
}

#[tauri::command]
pub async fn devices_reset(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DeviceActionResult, String> {
    let service = state.devices.clone();
    let result = tauri::async_runtime::spawn_blocking(move || service.reset())
        .await
        .map_err(|error| error.to_string())?;
    let _ = app.emit(
        "devices:state-changed",
        DeviceState {
            snapshot: result.snapshot.clone(),
        },
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_kind_detection() {
        assert_eq!(kind_of("Magic Keyboard"), "keyboard");
        assert_eq!(kind_of("罗技鼠标"), "mouse");
        assert_eq!(kind_of("AirPods Pro"), "headset");
        assert_eq!(kind_of("Studio Display"), "display");
        assert_eq!(kind_of("Xbox Controller"), "gamepad");
        assert_eq!(kind_of("USB Hub"), "other");
    }

    #[test]
    fn battery_parsing_and_clamping() {
        let battery = parse_battery(&serde_json::json!("85%")).unwrap();
        assert_eq!(battery.percent, Some(85.0));
        assert!(!battery.charging);
        let charging = parse_battery(&serde_json::json!(50)).unwrap();
        assert_eq!(charging.percent, Some(50.0));
        let unknown = parse_battery(&serde_json::json!("unknown")).unwrap();
        assert!(unknown.percent.is_none());
        assert_eq!(clamp_volume(33.6), Some(34.0));
        assert_eq!(clamp_volume(-5.0), Some(0.0));
        assert_eq!(clamp_volume(120.0), Some(100.0));
        assert_eq!(clamp_volume(f64::NAN), None);
    }

    #[test]
    fn unsupported_platform_snapshot() {
        let snapshot = empty_snapshot("linux");
        assert!(snapshot.supported);
        assert_eq!(snapshot.status, "loading");
        assert!(snapshot.devices.is_empty());
        assert!(snapshot.audio.master_volume.is_none());
    }
}
