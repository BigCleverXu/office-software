use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike, Weekday};
use serde::{Deserialize, Serialize};

pub const APP_MODULE_IDS: [&str; 15] = [
    "alarms", "calendar", "water", "market", "gold", "weather", "news", "notes", "files",
    "convert", "devices", "deskmate", "tasks", "sites", "games",
];

pub fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

pub fn is_app_module_id(value: &str) -> bool {
    APP_MODULE_IDS.contains(&value)
}

pub fn default_module() -> String {
    "alarms".to_string()
}

pub fn local_date_of(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(date) => date.format("%Y-%m-%d").to_string(),
        None => String::new(),
    }
}

pub fn local_clock_of(ms: i64) -> String {
    match Local.timestamp_millis_opt(ms).single() {
        Some(date) => date.format("%H:%M").to_string(),
        None => String::new(),
    }
}

pub fn local_clock_seconds(ms: i64) -> Option<String> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|date| date.format("%H:%M:%S").to_string())
}

pub fn local_day_range(ms: i64) -> (i64, i64) {
    let date = Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now);
    let start = Local
        .with_ymd_and_hms(date.year(), date.month(), date.day(), 0, 0, 0)
        .single()
        .unwrap_or(date);
    let next = start + chrono::Duration::days(1);
    (start.timestamp_millis(), next.timestamp_millis())
}

pub fn is_date_only(value: &str) -> bool {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
}

#[allow(dead_code)]
pub fn days_until(date: &str, today: NaiveDate) -> Option<i64> {
    let target = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some((target - today).num_days())
}

pub fn weekday_index(date: NaiveDate) -> i64 {
    match date.weekday() {
        Weekday::Sun => 0,
        Weekday::Mon => 1,
        Weekday::Tue => 2,
        Weekday::Wed => 3,
        Weekday::Thu => 4,
        Weekday::Fri => 5,
        Weekday::Sat => 6,
    }
}

#[allow(dead_code)]
pub fn format_hm(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|date| format!("{:02}:{:02}", date.hour(), date.minute()))
        .unwrap_or_default()
}

// ---------------- 设置 ----------------

/// 托盘电量刷新间隔可选档位（秒）。
pub const TRAY_REFRESH_INTERVAL_OPTIONS: [i64; 4] = [15, 30, 60, 120];
/// 低电量通知阈值可选档位（百分比）。
pub const TRAY_LOW_BATTERY_OPTIONS: [i64; 3] = [10, 20, 30];
pub const DEFAULT_TRAY_REFRESH_INTERVAL_SEC: i64 = 30;
pub const DEFAULT_TRAY_LOW_BATTERY_THRESHOLD: i64 = 20;
/// 默认唤起主窗口的全局快捷键（CommandOrControl 按平台展开）。
pub const DEFAULT_GLOBAL_SHORTCUT: &str = "CommandOrControl+Shift+Space";
/// 全局快捷键字符串最大长度，与前端截断长度一致。
pub const GLOBAL_SHORTCUT_MAX_LENGTH: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub launch_at_login: bool,
    pub theme: String,
    pub visible_modules: Vec<String>,
    /// 是否在系统托盘显示外设电量
    pub tray_battery_enabled: bool,
    /// 托盘电量刷新间隔（秒），仅允许 `TRAY_REFRESH_INTERVAL_OPTIONS`
    pub tray_battery_refresh_sec: i64,
    /// 低电量通知阈值（百分比），仅允许 `TRAY_LOW_BATTERY_OPTIONS`
    pub tray_low_battery_threshold: i64,
    /// 是否发送低电量系统通知
    pub tray_low_battery_notify: bool,
    /// 唤起主窗口的全局快捷键（accelerator）
    pub global_shortcut: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            theme: "system".to_string(),
            visible_modules: APP_MODULE_IDS.iter().map(|id| id.to_string()).collect(),
            tray_battery_enabled: true,
            tray_battery_refresh_sec: DEFAULT_TRAY_REFRESH_INTERVAL_SEC,
            tray_low_battery_threshold: DEFAULT_TRAY_LOW_BATTERY_THRESHOLD,
            tray_low_battery_notify: true,
            global_shortcut: DEFAULT_GLOBAL_SHORTCUT.to_string(),
        }
    }
}

pub fn normalize_visible_modules(value: &serde_json::Value) -> Vec<String> {
    let Some(items) = value.as_array() else {
        return APP_MODULE_IDS.iter().map(|id| id.to_string()).collect();
    };
    let mut picked = std::collections::HashSet::new();
    for item in items {
        if let Some(id) = item.as_str() {
            if is_app_module_id(id) {
                picked.insert(id.to_string());
            }
        }
    }
    let ordered: Vec<String> = APP_MODULE_IDS
        .iter()
        .filter(|id| picked.contains(**id))
        .map(|id| id.to_string())
        .collect();
    if ordered.is_empty() {
        APP_MODULE_IDS.iter().map(|id| id.to_string()).collect()
    } else {
        ordered
    }
}

fn normalize_choice(value: Option<i64>, options: &[i64], fallback: i64) -> i64 {
    value
        .filter(|value| options.contains(value))
        .unwrap_or(fallback)
}

pub fn normalize_app_settings(value: &serde_json::Value) -> AppSettings {
    let Some(record) = value.as_object() else {
        return AppSettings::default();
    };
    let launch = record
        .get("launchAtLogin")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let theme = match record.get("theme").and_then(|value| value.as_str()) {
        Some("light") => "light",
        Some("dark") => "dark",
        _ => "system",
    };
    let tray_battery_enabled = record
        .get("trayBatteryEnabled")
        .and_then(|value| value.as_bool())
        .unwrap_or(true);
    let tray_battery_refresh_sec = normalize_choice(
        record
            .get("trayBatteryRefreshSec")
            .and_then(|value| value.as_i64()),
        &TRAY_REFRESH_INTERVAL_OPTIONS,
        DEFAULT_TRAY_REFRESH_INTERVAL_SEC,
    );
    let tray_low_battery_threshold = normalize_choice(
        record
            .get("trayLowBatteryThreshold")
            .and_then(|value| value.as_i64()),
        &TRAY_LOW_BATTERY_OPTIONS,
        DEFAULT_TRAY_LOW_BATTERY_THRESHOLD,
    );
    let tray_low_battery_notify = record
        .get("trayLowBatteryNotify")
        .and_then(|value| value.as_bool())
        .unwrap_or(true);
    // 缺失 / 非字符串 / 空串回退默认，合法值 trim 后按上限截断。
    let global_shortcut = record
        .get("globalShortcut")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .chars()
                .take(GLOBAL_SHORTCUT_MAX_LENGTH)
                .collect::<String>()
        })
        .unwrap_or_else(|| DEFAULT_GLOBAL_SHORTCUT.to_string());
    AppSettings {
        launch_at_login: launch,
        theme: theme.to_string(),
        visible_modules: normalize_visible_modules(
            record
                .get("visibleModules")
                .unwrap_or(&serde_json::Value::Null),
        ),
        tray_battery_enabled,
        tray_battery_refresh_sec,
        tray_low_battery_threshold,
        tray_low_battery_notify,
        global_shortcut,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsViewState {
    pub settings: AppSettings,
    pub app_version: String,
    pub data_dir: String,
    pub auto_launch_supported: bool,
    pub platform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenDataDirResult {
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportBackupResult {
    pub canceled: bool,
    pub file_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTableReport {
    pub table: String,
    pub imported: i64,
    pub skipped: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportBackupResult {
    pub canceled: bool,
    pub file_path: Option<String>,
    pub backup_path: Option<String>,
    pub strategy: Option<String>,
    pub imported: i64,
    pub skipped: i64,
    pub tables: Vec<ImportTableReport>,
    pub ignored_tables: Vec<String>,
    pub needs_restart: bool,
    pub error: Option<String>,
}

// ---------------- 提醒 ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alarm {
    pub id: String,
    pub label: String,
    pub time: String,
    pub repeat: String,
    pub weekdays: Vec<i64>,
    pub interval_value: i64,
    pub interval_unit: String,
    pub next_fire_at: Option<i64>,
    pub enabled: bool,
    pub created_at: i64,
    pub last_fired_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlarmDraft {
    pub label: String,
    pub time: String,
    pub repeat: String,
    pub weekdays: Vec<i64>,
    pub interval_value: i64,
    pub interval_unit: String,
    pub enabled: bool,
}

pub fn normalize_alarm_value(value: &serde_json::Value) -> Alarm {
    let record = value.as_object();
    let text = |key: &str, fallback: &str| {
        record
            .and_then(|item| item.get(key))
            .and_then(|item| item.as_str())
            .unwrap_or(fallback)
            .to_string()
    };
    let number = |key: &str| {
        record
            .and_then(|item| item.get(key))
            .and_then(|item| item.as_i64())
    };
    let weekdays = record
        .and_then(|item| item.get("weekdays"))
        .and_then(|item| item.as_array())
        .map(|items| items.iter().filter_map(|item| item.as_i64()).collect())
        .unwrap_or_default();
    Alarm {
        id: record
            .and_then(|item| item.get("id"))
            .and_then(|item| item.as_str())
            .map(|item| item.to_string())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        label: text("label", ""),
        time: text("time", ""),
        repeat: text("repeat", "none"),
        weekdays,
        interval_value: number("intervalValue").unwrap_or(0),
        interval_unit: text("intervalUnit", "minutes"),
        next_fire_at: number("nextFireAt"),
        enabled: record
            .and_then(|item| item.get("enabled"))
            .and_then(|item| item.as_bool())
            .unwrap_or(true),
        created_at: number("createdAt").unwrap_or_else(now_ms),
        last_fired_at: number("lastFiredAt"),
    }
}

pub fn interval_ms(value: i64, unit: &str) -> i64 {
    if unit == "hours" {
        value.max(0) * 3_600_000
    } else {
        value.max(0) * 60_000
    }
}

// ---------------- 便签 ----------------

pub const NOTE_COLORS: [&str; 5] = ["default", "yellow", "green", "blue", "pink"];
pub const NOTE_CATEGORY_MAX_LENGTH: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    pub content: String,
    pub category: String,
    pub color: String,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteDraft {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub category: String,
    pub color: String,
    pub pinned: bool,
}

pub fn is_note_color(value: &str) -> bool {
    NOTE_COLORS.contains(&value)
}

pub fn normalize_note_category(value: &str) -> String {
    value
        .trim()
        .chars()
        .take(NOTE_CATEGORY_MAX_LENGTH)
        .collect()
}

// ---------------- 日历 ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Countdown {
    pub id: String,
    pub title: String,
    pub date: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CountdownDraft {
    pub title: String,
    pub date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HolidayEntry {
    pub date: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HolidayYear {
    pub year: i64,
    pub entries: Vec<HolidayEntry>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    pub date: String,
    pub start_at: i64,
    pub amount_ml: i64,
    pub source: String,
    pub source_id: String,
    pub created_at: i64,
}

// ---------------- 喝水 ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaterSettings {
    pub cup_ml: i64,
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaterRecord {
    pub id: String,
    pub amount_ml: i64,
    pub drank_at: i64,
    pub synced_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaterState {
    pub settings: WaterSettings,
    pub records: Vec<WaterRecord>,
    pub today_count: i64,
    pub today_total_ml: i64,
}

pub const MIN_CUP_ML: i64 = 50;
pub const MAX_CUP_ML: i64 = 2000;
pub const DEFAULT_CUP_ML: i64 = 500;

pub fn is_valid_cup_ml(value: i64) -> bool {
    (MIN_CUP_ML..=MAX_CUP_ML).contains(&value)
}

// ---------------- 行情 ----------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub symbol: String,
    pub code: String,
    pub market: String,
    pub name: String,
    pub price: Option<f64>,
    pub prev_close: Option<f64>,
    pub change: Option<f64>,
    pub change_percent: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub amount: Option<f64>,
    pub quote_time: Option<String>,
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchItem {
    pub code: String,
    pub symbol: String,
    pub market: String,
    pub name: String,
    pub added_at: i64,
    pub sort_order: i64,
    pub shares: f64,
    pub cost: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketPosition {
    pub shares: f64,
    pub cost: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketSettings {
    pub paused: bool,
    pub last_page: String,
    pub region: String,
}

impl Default for MarketSettings {
    fn default() -> Self {
        Self {
            paused: false,
            last_page: "alarms".to_string(),
            region: "cn".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketSnapshot {
    pub status: String,
    pub trading: bool,
    pub indices: Vec<Quote>,
    pub quotes: Vec<Quote>,
    pub updated_at: Option<i64>,
    pub updated_at_label: Option<String>,
    pub failure_count: i64,
    pub next_open_at: Option<i64>,
    pub next_open_label: Option<String>,
    pub closed_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceAlert {
    pub id: String,
    pub symbol: String,
    pub name: String,
    pub kind: String,
    pub threshold: Option<f64>,
    pub range_low: Option<f64>,
    pub range_high: Option<f64>,
    pub enabled: bool,
    pub created_at: i64,
    pub last_triggered_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceAlertDraft {
    pub symbol: String,
    pub name: String,
    pub kind: String,
    pub threshold: Option<f64>,
    pub range_low: Option<f64>,
    pub range_high: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketState {
    pub snapshot: MarketSnapshot,
    pub us: MarketSnapshot,
    pub watchlist: Vec<WatchItem>,
    pub alerts: Vec<PriceAlert>,
    pub settings: MarketSettings,
}

pub fn normalize_market_settings(value: Option<&serde_json::Value>) -> MarketSettings {
    let Some(record) = value.and_then(|value| value.as_object()) else {
        return MarketSettings::default();
    };
    MarketSettings {
        paused: record
            .get("paused")
            .and_then(|value| value.as_bool())
            .unwrap_or(false),
        last_page: record
            .get("lastPage")
            .and_then(|value| value.as_str())
            .filter(|value| is_app_module_id(value))
            .unwrap_or("alarms")
            .to_string(),
        region: match record.get("region").and_then(|value| value.as_str()) {
            Some("us") => "us".to_string(),
            _ => "cn".to_string(),
        },
    }
}

pub fn normalize_position(shares: Option<f64>, cost: Option<f64>) -> MarketPosition {
    let shares = shares.filter(|value| value.is_finite() && *value >= 0.0 && *value <= 1e9);
    let cost = cost.filter(|value| value.is_finite() && *value >= 0.0 && *value <= 1e6);
    match (shares, cost) {
        (Some(shares), Some(cost)) => MarketPosition { shares, cost },
        _ => MarketPosition {
            shares: 0.0,
            cost: 0.0,
        },
    }
}

pub fn normalize_market_item(value: &serde_json::Value) -> Option<WatchItem> {
    let record = value.as_object()?;
    let code_raw = record
        .get("code")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let symbol_raw = record
        .get("symbol")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let market_raw = record
        .get("market")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let mut code = code_raw.clone();
    let mut symbol = symbol_raw.clone();
    let mut market = market_raw.clone();
    if symbol.is_empty() || market.is_empty() {
        let candidate = if code.is_empty() {
            code_from_symbol(&symbol)
        } else {
            code.clone()
        };
        let derived = normalize_code(candidate.as_str())?;
        code = derived.0;
        symbol = derived.1;
        market = derived.2;
    }
    let position = normalize_position(
        record.get("shares").and_then(|value| value.as_f64()),
        record.get("cost").and_then(|value| value.as_f64()),
    );
    Some(WatchItem {
        code: if code.is_empty() {
            code_from_symbol(&symbol)
        } else {
            code
        },
        symbol,
        market,
        name: record
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        added_at: record
            .get("addedAt")
            .and_then(|value| value.as_i64())
            .unwrap_or_else(now_ms),
        sort_order: record
            .get("sortOrder")
            .and_then(|value| value.as_i64())
            .unwrap_or(0),
        shares: position.shares,
        cost: position.cost,
    })
}

pub fn normalize_code(input: &str) -> Option<(String, String, String)> {
    let code = input.trim();
    if code.len() != 6 || !code.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let first = code.chars().next()?;
    let market = match first {
        '6' | '9' => "sh",
        '0' | '3' => "sz",
        _ => return None,
    };
    Some((
        code.to_string(),
        format!("{market}{code}"),
        market.to_string(),
    ))
}

pub fn normalize_us_symbol(input: &str) -> Option<(String, String, String)> {
    let code = input.trim().to_uppercase();
    if code.is_empty() || code.len() > 10 {
        return None;
    }
    let mut chars = code.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if !code
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
    {
        return None;
    }
    Some((code.clone(), format!("us{code}"), "us".to_string()))
}

pub fn code_from_symbol(symbol: &str) -> String {
    let lower = symbol.to_lowercase();
    if lower.starts_with("sh") || lower.starts_with("sz") || lower.starts_with("us") {
        symbol[2..].to_string()
    } else {
        symbol.to_string()
    }
}

pub fn market_from_symbol(symbol: &str) -> String {
    if symbol.starts_with("sz") {
        "sz".to_string()
    } else if symbol.starts_with("us") {
        "us".to_string()
    } else {
        "sh".to_string()
    }
}

pub fn normalize_browser_id(value: &str) -> String {
    const IDS: [&str; 8] = [
        "system", "chrome", "edge", "firefox", "brave", "vivaldi", "opera", "safari",
    ];
    if IDS.contains(&value) {
        value.to_string()
    } else {
        "system".to_string()
    }
}

pub fn normalize_profile_id(value: &str, browser_id: &str) -> String {
    if browser_id == "system" {
        String::new()
    } else {
        value.trim().chars().take(512).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalize_code_maps_markets() {
        assert_eq!(
            normalize_code("600519"),
            Some(("600519".into(), "sh600519".into(), "sh".into()))
        );
        assert_eq!(
            normalize_code("000001"),
            Some(("000001".into(), "sz000001".into(), "sz".into()))
        );
        assert!(normalize_code("830000").is_none());
        assert!(normalize_code("60051").is_none());
        assert!(normalize_code("60051a").is_none());
    }

    #[test]
    fn us_symbol_validation() {
        assert_eq!(
            normalize_us_symbol(" brk.b "),
            Some(("BRK.B".into(), "usBRK.B".into(), "us".into()))
        );
        assert!(normalize_us_symbol("1ABC").is_none());
        assert!(normalize_us_symbol("A B").is_none());
        assert!(normalize_us_symbol("ABCDEFGHIJK").is_none());
    }

    #[test]
    fn tray_settings_normalize() {
        let defaults = normalize_app_settings(&json!({}));
        assert!(defaults.tray_battery_enabled);
        assert_eq!(defaults.tray_battery_refresh_sec, 30);
        assert_eq!(defaults.tray_low_battery_threshold, 20);
        assert!(defaults.tray_low_battery_notify);

        let custom = normalize_app_settings(&json!({
            "trayBatteryEnabled": false,
            "trayBatteryRefreshSec": 120,
            "trayLowBatteryThreshold": 10,
            "trayLowBatteryNotify": false
        }));
        assert!(!custom.tray_battery_enabled);
        assert_eq!(custom.tray_battery_refresh_sec, 120);
        assert_eq!(custom.tray_low_battery_threshold, 10);
        assert!(!custom.tray_low_battery_notify);

        // 非白名单数值回退默认档位。
        let invalid = normalize_app_settings(&json!({
            "trayBatteryRefreshSec": 45,
            "trayLowBatteryThreshold": 25
        }));
        assert_eq!(invalid.tray_battery_refresh_sec, 30);
        assert_eq!(invalid.tray_low_battery_threshold, 20);

        // 类型错误按缺省处理，不影响其他字段。
        let broken = normalize_app_settings(&json!({
            "trayBatteryEnabled": "yes",
            "trayBatteryRefreshSec": "60",
            "trayLowBatteryThreshold": null,
            "trayLowBatteryNotify": 1
        }));
        assert!(broken.tray_battery_enabled);
        assert_eq!(broken.tray_battery_refresh_sec, 30);
        assert_eq!(broken.tray_low_battery_threshold, 20);
        assert!(broken.tray_low_battery_notify);
    }

    #[test]
    fn global_shortcut_normalize() {
        // 默认值：缺失字段与 Default 实现保持一致。
        let defaults = normalize_app_settings(&json!({}));
        assert_eq!(defaults.global_shortcut, DEFAULT_GLOBAL_SHORTCUT);
        assert_eq!(
            AppSettings::default().global_shortcut,
            DEFAULT_GLOBAL_SHORTCUT
        );

        // 合法值保留并去除首尾空白。
        let custom = normalize_app_settings(&json!({ "globalShortcut": "  Alt+Shift+K  " }));
        assert_eq!(custom.global_shortcut, "Alt+Shift+K");

        // 非法类型与空白串回退默认值。
        let broken = normalize_app_settings(&json!({ "globalShortcut": 42 }));
        assert_eq!(broken.global_shortcut, DEFAULT_GLOBAL_SHORTCUT);
        let blank = normalize_app_settings(&json!({ "globalShortcut": "   " }));
        assert_eq!(blank.global_shortcut, DEFAULT_GLOBAL_SHORTCUT);

        // 超长字符串按上限截断。
        let long = normalize_app_settings(&json!({
            "globalShortcut": "A".repeat(GLOBAL_SHORTCUT_MAX_LENGTH + 10)
        }));
        assert_eq!(
            long.global_shortcut.chars().count(),
            GLOBAL_SHORTCUT_MAX_LENGTH
        );
    }

    #[test]
    fn settings_normalize_defaults() {
        let settings = normalize_app_settings(&json!({
            "theme": "dark",
            "visibleModules": ["market", "unknown", "market"]
        }));
        assert_eq!(settings.theme, "dark");
        assert_eq!(settings.visible_modules, vec!["market"]);
        let broken = normalize_app_settings(&json!("oops"));
        assert_eq!(broken.theme, "system");
        assert_eq!(broken.visible_modules.len(), APP_MODULE_IDS.len());
    }

    #[test]
    fn note_category_truncates() {
        assert_eq!(
            normalize_note_category("  工作记录一二三四五六七八九十  "),
            "工作记录一二三四五六七八"
        );
    }

    #[test]
    fn position_normalization() {
        let position = normalize_position(Some(100.0), Some(2.5));
        assert_eq!(position.shares, 100.0);
        assert_eq!(position.cost, 2.5);
        let fallback = normalize_position(Some(-1.0), None);
        assert_eq!(fallback.shares, 0.0);
        assert_eq!(fallback.cost, 0.0);
    }

    #[test]
    fn date_helpers() {
        assert!(!is_date_only("2026-02-29"));
        assert!(is_date_only("2024-02-29"));
        let today = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        assert_eq!(days_until("2026-03-05", today), Some(4));
        assert_eq!(days_until("2026-02-28", today), Some(-1));
        assert_eq!(days_until("bad", today), None);
    }
}
