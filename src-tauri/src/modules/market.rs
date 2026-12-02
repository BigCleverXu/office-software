use crate::db::Db;
use crate::models::*;
use crate::state::AppState;
use chrono::{Datelike, Duration, Local, TimeZone, Timelike, Utc};
use chrono_tz::America::New_York;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_notification::NotificationExt;

pub const CN_INDEX_SYMBOLS: [&str; 3] = ["sh000001", "sz399001", "sz399006"];
pub const US_INDEX_SYMBOLS: [&str; 4] = ["usDJI", "usIXIC", "usNDX", "usINX"];
pub const REFRESH_INTERVAL_MS: u64 = 3000;
pub const US_REFRESH_INTERVAL_MS: u64 = 5000;
pub const BACKOFF_INTERVAL_MS: u64 = 30000;
pub const FAILURE_THRESHOLD: i64 = 3;

fn index_name(symbol: &str) -> &'static str {
    match symbol {
        "sh000001" => "上证指数",
        "sz399001" => "深证成指",
        "sz399006" => "创业板指",
        "usDJI" => "道琼斯",
        "usIXIC" => "纳斯达克",
        "usNDX" => "纳斯达克100",
        "usINX" => "标普500",
        _ => "指数",
    }
}

fn empty_quote(symbol: &str, name: &str) -> Quote {
    Quote {
        symbol: symbol.to_string(),
        code: code_from_symbol(symbol),
        market: market_from_symbol(symbol),
        name: name.to_string(),
        price: None,
        prev_close: None,
        change: None,
        change_percent: None,
        open: None,
        high: None,
        low: None,
        amount: None,
        quote_time: None,
        missing: true,
    }
}

// ---------------- 存储 ----------------

#[derive(Clone)]
pub struct MarketStore {
    pub db: Arc<Db>,
}

impl MarketStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<WatchItem> {
        let position = normalize_position(row.get("shares").ok(), row.get("cost").ok());
        Ok(WatchItem {
            code: row.get("code")?,
            symbol: row.get("symbol")?,
            market: row.get("market")?,
            name: row.get("name")?,
            added_at: row.get("added_at")?,
            sort_order: row.get("sort_order")?,
            shares: position.shares,
            cost: position.cost,
        })
    }

    pub fn get_watchlist(&self) -> Vec<WatchItem> {
        let conn = self.db.conn();
        let Ok(mut statement) =
            conn.prepare("SELECT * FROM watchlist ORDER BY sort_order ASC, added_at ASC")
        else {
            return Vec::new();
        };
        let result = match statement.query_map([], Self::row_to_item) {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    fn find(&self, symbol: &str) -> Option<WatchItem> {
        let conn = self.db.conn();
        conn.query_row(
            "SELECT * FROM watchlist WHERE symbol = ?",
            [symbol],
            Self::row_to_item,
        )
        .ok()
    }

    pub fn has(&self, symbol: &str) -> bool {
        self.find(symbol).is_some()
    }

    pub fn add_watch(
        &self,
        code: &str,
        symbol: &str,
        market: &str,
        name: &str,
        position: MarketPosition,
    ) -> WatchItem {
        if let Some(existing) = self.find(symbol) {
            return existing;
        }
        let conn = self.db.conn();
        let max_order: Option<i64> = conn
            .query_row("SELECT MAX(sort_order) FROM watchlist", [], |row| {
                row.get(0)
            })
            .ok()
            .flatten();
        let item = WatchItem {
            code: code.to_string(),
            symbol: symbol.to_string(),
            market: market.to_string(),
            name: name.to_string(),
            added_at: now_ms(),
            sort_order: max_order.unwrap_or(-1) + 1,
            shares: position.shares,
            cost: position.cost,
        };
        let _ = conn.execute(
            r#"INSERT INTO watchlist (symbol, code, market, name, added_at, sort_order, shares, cost)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
            rusqlite::params![
                item.symbol,
                item.code,
                item.market,
                item.name,
                item.added_at,
                item.sort_order,
                item.shares,
                item.cost
            ],
        );
        item
    }

    pub fn update_position(&self, symbol: &str, position: &MarketPosition) -> Option<WatchItem> {
        if !valid_position(position) {
            return None;
        }
        let current = self.find(symbol)?;
        let _ = self.db.conn().execute(
            "UPDATE watchlist SET shares = ?, cost = ? WHERE symbol = ?",
            rusqlite::params![position.shares, position.cost, symbol],
        );
        Some(WatchItem {
            shares: position.shares,
            cost: position.cost,
            ..current
        })
    }

    pub fn remove_watch(&self, symbol: &str) -> Vec<WatchItem> {
        let conn = self.db.conn();
        let _ = conn.execute_batch("BEGIN");
        let _ = conn.execute("DELETE FROM market_alerts WHERE symbol = ?", [symbol]);
        let _ = conn.execute("DELETE FROM watchlist WHERE symbol = ?", [symbol]);
        let _ = conn.execute_batch("COMMIT");
        drop(conn);
        self.get_watchlist()
    }

    pub fn get_settings(&self) -> MarketSettings {
        let read = |key: &str| {
            self.db
                .read_setting(key)
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        };
        MarketSettings {
            paused: read("paused")
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
            last_page: read("lastPage")
                .and_then(|value| value.as_str().map(str::to_string))
                .filter(|value| is_app_module_id(value))
                .unwrap_or_else(default_module),
            region: match read("region").and_then(|value| value.as_str().map(str::to_string)) {
                Some(value) if value == "us" => "us".to_string(),
                _ => "cn".to_string(),
            },
        }
    }

    pub fn update_settings(&self, patch: &MarketSettings) -> MarketSettings {
        let _ = self.db.write_setting("paused", &patch.paused.to_string());
        let _ = self.db.write_setting(
            "lastPage",
            &serde_json::to_string(&patch.last_page).unwrap_or_else(|_| "\"alarms\"".into()),
        );
        let _ = self.db.write_setting(
            "region",
            &serde_json::to_string(&patch.region).unwrap_or_else(|_| "\"cn\"".into()),
        );
        self.get_settings()
    }

    pub fn set_paused(&self, paused: bool) -> MarketSettings {
        let mut settings = self.get_settings();
        settings.paused = paused;
        self.update_settings(&settings)
    }

    pub fn set_last_page(&self, page: &str) -> MarketSettings {
        let mut settings = self.get_settings();
        if is_app_module_id(page) {
            settings.last_page = page.to_string();
        }
        self.update_settings(&settings)
    }

    pub fn set_region(&self, region: &str) -> MarketSettings {
        let mut settings = self.get_settings();
        settings.region = if region == "us" { "us" } else { "cn" }.to_string();
        self.update_settings(&settings)
    }
}

fn valid_position(position: &MarketPosition) -> bool {
    position.shares.is_finite()
        && (0.0..=1e9).contains(&position.shares)
        && position.cost.is_finite()
        && (0.0..=1e6).contains(&position.cost)
}

fn alert_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PriceAlert> {
    let kind: String = row.get("kind")?;
    Ok(PriceAlert {
        id: row.get("id")?,
        symbol: row.get("symbol")?,
        name: row.get("name")?,
        kind: if matches!(kind.as_str(), "above" | "below" | "range") {
            kind
        } else {
            "above".to_string()
        },
        threshold: row.get("threshold")?,
        range_low: row.get("range_low")?,
        range_high: row.get("range_high")?,
        enabled: row.get::<_, i64>("enabled")? == 1,
        created_at: row.get("created_at")?,
        last_triggered_at: row.get("last_triggered_at")?,
    })
}

#[derive(Clone)]
pub struct MarketAlertStore {
    pub db: Arc<Db>,
}

impl MarketAlertStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn get_all(&self) -> Vec<PriceAlert> {
        let conn = self.db.conn();
        let Ok(mut statement) =
            conn.prepare("SELECT * FROM market_alerts ORDER BY created_at ASC, rowid ASC")
        else {
            return Vec::new();
        };
        let result = match statement.query_map([], alert_from_row) {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    fn get_by_id(&self, id: &str) -> Option<PriceAlert> {
        self.db
            .conn()
            .query_row("SELECT * FROM market_alerts WHERE id = ?", [id], |row| {
                alert_from_row(row)
            })
            .ok()
    }

    pub fn create(&self, draft: &PriceAlertDraft) -> PriceAlert {
        let alert = PriceAlert {
            id: uuid::Uuid::new_v4().to_string(),
            symbol: draft.symbol.clone(),
            name: draft.name.clone(),
            kind: draft.kind.clone(),
            threshold: draft.threshold,
            range_low: draft.range_low,
            range_high: draft.range_high,
            enabled: true,
            created_at: now_ms(),
            last_triggered_at: None,
        };
        let _ = self.db.conn().execute(
            r#"INSERT INTO market_alerts (
                id, symbol, name, kind, threshold, range_low, range_high,
                enabled, created_at, last_triggered_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, NULL)"#,
            rusqlite::params![
                alert.id,
                alert.symbol,
                alert.name,
                alert.kind,
                alert.threshold,
                alert.range_low,
                alert.range_high,
                alert.created_at
            ],
        );
        alert
    }

    pub fn remove(&self, id: &str) {
        let _ = self
            .db
            .conn()
            .execute("DELETE FROM market_alerts WHERE id = ?", [id]);
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Option<PriceAlert> {
        let current = self.get_by_id(id)?;
        let _ = self.db.conn().execute(
            "UPDATE market_alerts SET enabled = ? WHERE id = ?",
            rusqlite::params![if enabled { 1 } else { 0 }, id],
        );
        Some(PriceAlert { enabled, ..current })
    }

    pub fn mark_triggered(&self, id: &str, at: i64) -> Option<PriceAlert> {
        let current = self.get_by_id(id)?;
        let _ = self.db.conn().execute(
            "UPDATE market_alerts SET enabled = 0, last_triggered_at = ? WHERE id = ?",
            rusqlite::params![at, id],
        );
        Some(PriceAlert {
            enabled: false,
            last_triggered_at: Some(at),
            ..current
        })
    }
}

// ---------------- 行情解析 ----------------

fn round4(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}

fn to_finite(raw: Option<&String>) -> Option<f64> {
    let text = raw?.trim();
    if text.is_empty() || text == "--" {
        return None;
    }
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn parse_quote_line(line: &str) -> Option<(String, Vec<String>)> {
    let start = line.find("v_")?;
    let rest = &line[start + 2..];
    let quote_start = rest.find('"')?;
    let symbol = rest[..quote_start].trim_end_matches('=').to_string();
    let payload = &rest[quote_start + 1..];
    let end = payload.rfind('"')?;
    Some((
        symbol,
        payload[..end]
            .split('~')
            .map(|item| item.to_string())
            .collect(),
    ))
}

fn clock_from_stamp14(payload: &[String]) -> Option<String> {
    for field in payload {
        let digits: String = field.chars().filter(|ch| ch.is_ascii_digit()).collect();
        if digits.len() == 14 {
            return Some(format!(
                "{}:{}:{}",
                &digits[8..10],
                &digits[10..12],
                &digits[12..14]
            ));
        }
    }
    None
}

fn build_quote(symbol: &str, payload: Option<&Vec<String>>, us: bool) -> Quote {
    let Some(payload) = payload else {
        return empty_quote(symbol, "");
    };
    let name = payload
        .get(1)
        .map(|item| item.trim())
        .unwrap_or("")
        .to_string();
    let mut price = to_finite(payload.get(3));
    if price == Some(0.0) {
        price = None;
    }
    let prev_close = to_finite(payload.get(4));
    let open = to_finite(payload.get(5));
    let high = to_finite(payload.get(33));
    let low = to_finite(payload.get(34));
    let amount_raw = to_finite(payload.get(37));
    let amount = if us {
        amount_raw
    } else {
        amount_raw.map(|value| value * 10000.0)
    };
    let missing = price.is_none();
    let change = match (price, prev_close) {
        (Some(price), Some(prev)) => Some(round4(price - prev)),
        _ => None,
    };
    let change_percent = match (price, prev_close) {
        (Some(price), Some(prev)) if prev != 0.0 => Some(round4(((price - prev) / prev) * 100.0)),
        _ => None,
    };
    Quote {
        symbol: symbol.to_string(),
        code: code_from_symbol(symbol),
        market: market_from_symbol(symbol),
        name,
        price,
        prev_close,
        change,
        change_percent,
        open,
        high,
        low,
        amount,
        quote_time: if us {
            payload
                .get(30)
                .map(|item| item.trim())
                .filter(|item| item.len() >= 8)
                .map(|item| item[item.len() - 8..].to_string())
                .filter(|clock| clock.len() == 8 && clock.chars().nth(2) == Some(':'))
        } else {
            clock_from_stamp14(payload)
        },
        missing,
    }
}

pub fn parse_quote_response(text: &str, requested: &[String], us: bool) -> Vec<Quote> {
    let mut by_symbol: HashMap<String, Vec<String>> = HashMap::new();
    for line in text.split(['\r', '\n']) {
        if let Some((symbol, payload)) = parse_quote_line(line.trim()) {
            by_symbol.insert(symbol.to_lowercase(), payload);
        }
    }
    requested
        .iter()
        .map(|symbol| build_quote(symbol, by_symbol.get(&symbol.to_lowercase()), us))
        .collect()
}

async fn fetch_quotes(symbols: &[String], us: bool) -> Result<Vec<Quote>, String> {
    if symbols.is_empty() {
        return Ok(Vec::new());
    }
    let client = reqwest::Client::new();
    let url = format!("https://qt.gtimg.cn/q={}", symbols.join(","));
    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("行情请求失败：HTTP {}", response.status()));
    }
    let bytes = response.bytes().await.map_err(|error| error.to_string())?;
    let (text, _, _) = encoding_rs::GBK.decode(&bytes);
    Ok(parse_quote_response(&text, symbols, us))
}

// ---------------- 调度器 ----------------

#[derive(Default)]
struct SideState {
    quotes: Vec<Quote>,
    updated_at: Option<i64>,
    failure_count: i64,
    status: String,
    trading: bool,
    next_open_at: Option<i64>,
    next_open_label: Option<String>,
    closed_reason: Option<String>,
    last_data_ms: Option<i64>,
    stagnant_since: Option<i64>,
    data_session: Option<String>,
    holiday_until: Option<i64>,
}

pub struct MarketService {
    pub store: MarketStore,
    pub alerts: MarketAlertStore,
    cn: Mutex<SideState>,
    us: Mutex<SideState>,
}

impl MarketService {
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            store: MarketStore::new(db.clone()),
            alerts: MarketAlertStore::new(db),
            cn: Mutex::new(SideState {
                status: "loading".to_string(),
                ..Default::default()
            }),
            us: Mutex::new(SideState {
                status: "loading".to_string(),
                ..Default::default()
            }),
        }
    }

    fn snapshot_of(&self, side: &SideState, watchlist: Vec<WatchItem>, us: bool) -> MarketSnapshot {
        let symbols: Vec<&str> = if us {
            US_INDEX_SYMBOLS.to_vec()
        } else {
            CN_INDEX_SYMBOLS.to_vec()
        };
        let indices = symbols
            .iter()
            .map(|symbol| {
                side.quotes
                    .iter()
                    .find(|quote| quote.symbol.eq_ignore_ascii_case(symbol))
                    .cloned()
                    .map(|quote| {
                        if quote.name.is_empty() {
                            Quote {
                                name: index_name(symbol).to_string(),
                                ..quote
                            }
                        } else {
                            quote
                        }
                    })
                    .unwrap_or_else(|| empty_quote(symbol, index_name(symbol)))
            })
            .collect();
        let quotes = watchlist
            .into_iter()
            .map(|item| {
                side.quotes
                    .iter()
                    .find(|quote| quote.symbol.eq_ignore_ascii_case(&item.symbol))
                    .cloned()
                    .map(|quote| {
                        if quote.name.is_empty() {
                            Quote {
                                name: item.name.clone(),
                                ..quote
                            }
                        } else {
                            quote
                        }
                    })
                    .unwrap_or_else(|| empty_quote(&item.symbol, &item.name))
            })
            .collect();
        MarketSnapshot {
            status: side.status.clone(),
            trading: side.trading,
            indices,
            quotes,
            updated_at: side.updated_at,
            updated_at_label: side.updated_at.and_then(local_clock_seconds),
            failure_count: side.failure_count,
            next_open_at: side.next_open_at,
            next_open_label: side.next_open_label.clone(),
            closed_reason: side.closed_reason.clone(),
        }
    }

    pub fn state(&self) -> MarketState {
        let watchlist = self.store.get_watchlist();
        let settings = self.store.get_settings();
        let cn_watch: Vec<WatchItem> = watchlist
            .iter()
            .filter(|item| item.market != "us")
            .cloned()
            .collect();
        let us_watch: Vec<WatchItem> = watchlist
            .iter()
            .filter(|item| item.market == "us")
            .cloned()
            .collect();
        MarketState {
            snapshot: self.snapshot_of(&self.cn.lock(), cn_watch, false),
            us: self.snapshot_of(&self.us.lock(), us_watch, true),
            watchlist,
            alerts: self.alerts.get_all(),
            settings,
        }
    }

    fn update_side(&self, us: bool, quotes: Vec<Quote>, at: i64, trading: bool) {
        let mut side = if us { self.us.lock() } else { self.cn.lock() };
        side.quotes = quotes;
        side.updated_at = Some(at);
        side.failure_count = 0;
        side.status = "ok".to_string();
        side.trading = trading;
        side.next_open_at = None;
        side.next_open_label = None;
        side.closed_reason = None;
    }

    fn fail_side(&self, us: bool) {
        let mut side = if us { self.us.lock() } else { self.cn.lock() };
        side.failure_count += 1;
        side.status = if side.updated_at.is_some() {
            "failed".to_string()
        } else {
            "load-failed".to_string()
        };
    }

    fn set_closed(&self, us: bool, at: i64, label: String, reason: String, trading: bool) {
        let mut side = if us { self.us.lock() } else { self.cn.lock() };
        side.status = "closed".to_string();
        side.trading = trading;
        side.next_open_at = Some(at);
        side.next_open_label = Some(label);
        side.closed_reason = Some(reason);
    }

    fn set_paused_status(&self, us: bool, paused: bool) {
        let mut side = if us { self.us.lock() } else { self.cn.lock() };
        side.status = if paused { "paused" } else { "loading" }.to_string();
        side.trading = false;
        side.next_open_at = None;
        side.next_open_label = None;
        side.closed_reason = None;
    }

    /// 节假日停滞判定：交易时段内数据时间连续 60 秒不前进即视为休市
    fn track_cn_stagnation(&self, now: i64, quotes: &[Quote]) -> Option<i64> {
        let session_start = cn_session_start(now)?;
        let session_key = format!("{}|{}", local_date_of(now), session_start);
        let mut side = self.cn.lock();
        if side.data_session.as_deref() != Some(session_key.as_str()) {
            side.data_session = Some(session_key);
            side.last_data_ms = None;
            side.stagnant_since = None;
        }
        let Some(data_time) = max_quote_time_ms(now, quotes) else {
            return None;
        };
        if side
            .last_data_ms
            .map(|value| data_time > value)
            .unwrap_or(true)
        {
            side.last_data_ms = Some(data_time);
            side.stagnant_since = None;
            return None;
        }
        if now - session_start < 90_000 {
            return None;
        }
        if side.stagnant_since.is_none() {
            side.stagnant_since = Some(now);
        }
        if now - side.stagnant_since.unwrap_or(now) >= 60_000 {
            let until = next_cn_session_start(now);
            side.holiday_until = Some(until);
            return Some(until);
        }
        None
    }

    fn evaluate_alerts(&self, quotes: &[Quote], trading: bool, app: &AppHandle) -> i64 {
        if !trading {
            return 0;
        }
        let map: HashMap<String, &Quote> = quotes
            .iter()
            .map(|quote| (quote.symbol.to_lowercase(), quote))
            .collect();
        let mut triggered = 0i64;
        for alert in self.alerts.get_all() {
            if !alert.enabled {
                continue;
            }
            let Some(quote) = map.get(&alert.symbol.to_lowercase()) else {
                continue;
            };
            if quote.missing || quote.price.is_none() {
                continue;
            }
            let price = quote.price.unwrap_or(0.0);
            if !matches_alert(&alert, price) {
                continue;
            }
            let _ = self.alerts.mark_triggered(&alert.id, now_ms());
            let _ = app
                .notification()
                .builder()
                .title(format!("{} 触发价格提醒", alert.name))
                .body(format!("现价 {:.2}", price))
                .show();
            triggered += 1;
        }
        triggered
    }
}

fn matches_alert(alert: &PriceAlert, price: f64) -> bool {
    match alert.kind.as_str() {
        "above" => alert.threshold.map(|value| price >= value).unwrap_or(false),
        "below" => alert.threshold.map(|value| price <= value).unwrap_or(false),
        "range" => match (alert.range_low, alert.range_high) {
            (Some(low), Some(high)) => price >= low && price <= high,
            _ => false,
        },
        _ => false,
    }
}

// ---------------- 交易时段 ----------------

fn is_weekday_cn(now: i64) -> bool {
    Local
        .timestamp_millis_opt(now)
        .single()
        .map(|date| {
            let weekday = date.weekday().number_from_monday();
            weekday <= 5
        })
        .unwrap_or(false)
}

fn seconds_of_day(now: i64) -> i64 {
    Local
        .timestamp_millis_opt(now)
        .single()
        .map(|date| date.hour() as i64 * 3600 + date.minute() as i64 * 60 + date.second() as i64)
        .unwrap_or(0)
}

pub fn is_cn_trading_time(now: i64) -> bool {
    if !is_weekday_cn(now) {
        return false;
    }
    let sec = seconds_of_day(now);
    let morning = (9 * 3600 + 30 * 60..11 * 3600 + 30 * 60).contains(&sec);
    let afternoon = (13 * 3600..15 * 3600).contains(&sec);
    morning || afternoon
}

fn cn_at_clock(now: i64, hour: u32, minute: u32) -> i64 {
    let date = Local
        .timestamp_millis_opt(now)
        .single()
        .unwrap_or_else(Local::now);
    Local
        .with_ymd_and_hms(date.year(), date.month(), date.day(), hour, minute, 0)
        .single()
        .map(|value| value.timestamp_millis())
        .unwrap_or(now)
}

fn next_cn_trading_open(now: i64) -> i64 {
    let mut cursor = Local
        .timestamp_millis_opt(now)
        .single()
        .unwrap_or_else(Local::now)
        .date_naive()
        + Duration::days(1);
    loop {
        let weekday = cursor.weekday().number_from_monday();
        if weekday <= 5 {
            if let Some(value) = Local
                .from_local_datetime(&cursor.and_hms_opt(9, 30, 0).unwrap())
                .single()
            {
                return value.timestamp_millis();
            }
        }
        cursor += Duration::days(1);
    }
}

fn date_label(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|date| date.format("%m-%d").to_string())
        .unwrap_or_default()
}

fn cn_session_start(now: i64) -> Option<i64> {
    if !is_cn_trading_time(now) {
        return None;
    }
    let sec = seconds_of_day(now);
    if sec < 11 * 3600 + 30 * 60 {
        Some(cn_at_clock(now, 9, 30))
    } else {
        Some(cn_at_clock(now, 13, 0))
    }
}

fn next_cn_session_start(now: i64) -> i64 {
    let sec = seconds_of_day(now);
    if is_weekday_cn(now) && sec < 13 * 3600 {
        cn_at_clock(now, 13, 0)
    } else {
        next_cn_trading_open(now)
    }
}

fn max_quote_time_ms(now: i64, quotes: &[Quote]) -> Option<i64> {
    let date = Local.timestamp_millis_opt(now).single()?;
    let mut max: Option<i64> = None;
    for quote in quotes {
        let Some(clock) = quote.quote_time.as_deref() else {
            continue;
        };
        let parts: Vec<i64> = clock
            .split(':')
            .filter_map(|part| part.parse::<i64>().ok())
            .collect();
        if parts.len() != 3 {
            continue;
        }
        let at = Local
            .with_ymd_and_hms(
                date.year(),
                date.month(),
                date.day(),
                parts[0] as u32,
                parts[1] as u32,
                parts[2] as u32,
            )
            .single()?
            .timestamp_millis();
        if max.map(|value| at > value).unwrap_or(true) {
            max = Some(at);
        }
    }
    max
}

pub fn next_cn_open(now: i64) -> (i64, String, String) {
    if !is_weekday_cn(now) {
        let at = next_cn_trading_open(now);
        return (
            at,
            format!("{} 09:30 开盘", date_label(at)),
            "周末休市".to_string(),
        );
    }
    let sec = seconds_of_day(now);
    if sec < 9 * 3600 + 30 * 60 {
        return (
            cn_at_clock(now, 9, 30),
            "09:30 开盘".to_string(),
            "开盘前".to_string(),
        );
    }
    if (11 * 3600 + 30 * 60..13 * 3600).contains(&sec) {
        return (
            cn_at_clock(now, 13, 0),
            "13:00 恢复".to_string(),
            "午间休市".to_string(),
        );
    }
    let at = next_cn_trading_open(now);
    (
        at,
        format!("{} 09:30 开盘", date_label(at)),
        "已收盘".to_string(),
    )
}

fn is_us_open(now: i64) -> bool {
    let Some(utc) = Utc.timestamp_millis_opt(now).single() else {
        return false;
    };
    let et = utc.with_timezone(&New_York);
    let weekday = et.weekday().number_from_monday();
    if weekday > 5 {
        return false;
    }
    let minutes = et.hour() as i64 * 60 + et.minute() as i64;
    (9 * 60 + 30..16 * 60).contains(&minutes)
}

fn us_closed_reason(now: i64) -> String {
    let Some(utc) = Utc.timestamp_millis_opt(now).single() else {
        return "已收盘".to_string();
    };
    let et = utc.with_timezone(&New_York);
    if et.weekday().number_from_monday() > 5 {
        return "周末休市".to_string();
    }
    let minutes = et.hour() as i64 * 60 + et.minute() as i64;
    if minutes < 9 * 60 + 30 {
        "开盘前".to_string()
    } else if minutes >= 16 * 60 {
        "已收盘".to_string()
    } else {
        String::new()
    }
}

fn next_us_open(now: i64) -> (i64, String) {
    let Some(utc) = Utc.timestamp_millis_opt(now).single() else {
        return (now, String::new());
    };
    let et = utc.with_timezone(&New_York);
    let now_parts = (et.year(), et.month(), et.day());
    for offset in 0..8 {
        let date = et.date_naive() + Duration::days(offset);
        let weekday = date.weekday().number_from_monday();
        if weekday > 5 {
            continue;
        }
        let Some(start) = New_York
            .with_ymd_and_hms(date.year(), date.month(), date.day(), 9, 30, 0)
            .single()
        else {
            continue;
        };
        let at = start.timestamp_millis();
        if at <= now {
            continue;
        }
        let same_day =
            date.year() == now_parts.0 && date.month() == now_parts.1 && date.day() == now_parts.2;
        if same_day {
            return (at, "09:30 开盘".to_string());
        }
        return (at, format!("{} 09:30 开盘", date_label(at)));
    }
    (now, String::new())
}

fn emit_state(app: &AppHandle, service: &MarketService) {
    let state = service.state();
    let _ = app.emit("market:state-changed", state);
}

pub fn update_tray(app: &AppHandle, service: &MarketService) {
    let state = service.state();
    let shanghai = state
        .snapshot
        .indices
        .iter()
        .find(|quote| quote.symbol == "sh000001");
    let text = match shanghai {
        Some(quote) if !quote.missing && quote.price.is_some() => {
            let price = quote.price.unwrap_or(0.0);
            let percent = quote.change_percent.unwrap_or(0.0);
            format!("上证指数 {:.2} {:+.2}%", price, percent)
        }
        _ => "上证指数 --".to_string(),
    };
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(text));
    }
}

pub fn start_schedulers(app: AppHandle, service: Arc<MarketService>) {
    let cn_app = app.clone();
    let cn_service = service.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let settings = cn_service.store.get_settings();
            if settings.paused {
                cn_service.set_paused_status(false, true);
                emit_state(&cn_app, &cn_service);
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
            let now = now_ms();
            let holiday_until = cn_service.cn.lock().holiday_until;
            if let Some(until) = holiday_until {
                if now < until {
                    cn_service.set_closed(
                        false,
                        until,
                        format!("{} 09:30 开盘", date_label(until)),
                        "节假日休市".to_string(),
                        false,
                    );
                    emit_state(&cn_app, &cn_service);
                    let delay = (until - now).clamp(5_000, 60_000);
                    tokio::time::sleep(std::time::Duration::from_millis(delay as u64)).await;
                    continue;
                }
                let mut side = cn_service.cn.lock();
                side.holiday_until = None;
                side.stagnant_since = None;
                side.last_data_ms = None;
                side.data_session = None;
            }
            if !is_cn_trading_time(now) {
                let (at, label, reason) = next_cn_open(now);
                cn_service.set_closed(false, at, label, reason, false);
                emit_state(&cn_app, &cn_service);
                let delay = (at - now - 60_000).clamp(1_000, 60_000);
                tokio::time::sleep(std::time::Duration::from_millis(delay as u64)).await;
                continue;
            }
            let watchlist: Vec<WatchItem> = cn_service
                .store
                .get_watchlist()
                .into_iter()
                .filter(|item| item.market != "us")
                .collect();
            let mut symbols: Vec<String> = CN_INDEX_SYMBOLS
                .iter()
                .map(|symbol| symbol.to_string())
                .collect();
            symbols.extend(watchlist.iter().map(|item| item.symbol.clone()));
            match fetch_quotes(&symbols, false).await {
                Ok(quotes) => {
                    if let Some(until) = cn_service.track_cn_stagnation(now, &quotes) {
                        cn_service.set_closed(
                            false,
                            until,
                            format!("{} 09:30 开盘", date_label(until)),
                            "节假日休市".to_string(),
                            false,
                        );
                        emit_state(&cn_app, &cn_service);
                        let delay = (until - now).clamp(5_000, 60_000);
                        tokio::time::sleep(std::time::Duration::from_millis(delay as u64)).await;
                        continue;
                    }
                    cn_service.update_side(false, quotes.clone(), now_ms(), true);
                    let triggered = cn_service.evaluate_alerts(&quotes, true, &cn_app);
                    if triggered > 0 {
                        let _ = cn_app.emit("market:state-changed", cn_service.state());
                    }
                    emit_state(&cn_app, &cn_service);
                    update_tray(&cn_app, &cn_service);
                }
                Err(_) => {
                    cn_service.fail_side(false);
                    emit_state(&cn_app, &cn_service);
                }
            }
            let failures = cn_service.cn.lock().failure_count;
            let interval = if failures >= FAILURE_THRESHOLD {
                BACKOFF_INTERVAL_MS
            } else {
                REFRESH_INTERVAL_MS
            };
            tokio::time::sleep(std::time::Duration::from_millis(interval)).await;
        }
    });

    let us_app = app.clone();
    let us_service = service.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let settings = us_service.store.get_settings();
            if settings.paused {
                us_service.set_paused_status(true, true);
                emit_state(&us_app, &us_service);
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
            let now = now_ms();
            if !is_us_open(now) {
                let (at, label) = next_us_open(now);
                us_service.set_closed(true, at, label, us_closed_reason(now), false);
                emit_state(&us_app, &us_service);
                let delay = (at - now).clamp(5_000, 60_000);
                tokio::time::sleep(std::time::Duration::from_millis(delay as u64)).await;
                continue;
            }
            let watchlist: Vec<WatchItem> = us_service
                .store
                .get_watchlist()
                .into_iter()
                .filter(|item| item.market == "us")
                .collect();
            let mut symbols: Vec<String> = US_INDEX_SYMBOLS
                .iter()
                .map(|symbol| symbol.to_string())
                .collect();
            symbols.extend(watchlist.iter().map(|item| item.symbol.clone()));
            if watchlist.is_empty() {
                // 美股指数固定展示，无自选股也刷新
            }
            match fetch_quotes(&symbols, true).await {
                Ok(quotes) => {
                    us_service.update_side(true, quotes.clone(), now_ms(), true);
                    us_service.evaluate_alerts(&quotes, true, &us_app);
                    emit_state(&us_app, &us_service);
                }
                Err(_) => {
                    us_service.fail_side(true);
                    emit_state(&us_app, &us_service);
                }
            }
            let failures = us_service.us.lock().failure_count;
            let interval = if failures >= FAILURE_THRESHOLD {
                BACKOFF_INTERVAL_MS
            } else {
                US_REFRESH_INTERVAL_MS
            };
            tokio::time::sleep(std::time::Duration::from_millis(interval)).await;
        }
    });
}

// ---------------- 命令 ----------------

fn parse_alert_draft(raw: &Value) -> Option<PriceAlertDraft> {
    let record = raw.as_object()?;
    let symbol = record.get("symbol")?.as_str()?.trim().to_string();
    if symbol.is_empty() {
        return None;
    }
    let name = record
        .get("name")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let kind = record.get("kind")?.as_str()?;
    let price = |key: &str| {
        record
            .get(key)
            .and_then(|value| value.as_f64())
            .filter(|value| value.is_finite() && *value > 0.0 && *value <= 1e6)
    };
    match kind {
        "above" | "below" => Some(PriceAlertDraft {
            symbol,
            name,
            kind: kind.to_string(),
            threshold: price("threshold"),
            range_low: None,
            range_high: None,
        })
        .filter(|draft| draft.threshold.is_some()),
        "range" => {
            let low = price("rangeLow")?;
            let high = price("rangeHigh")?;
            if low >= high {
                return None;
            }
            Some(PriceAlertDraft {
                symbol,
                name,
                kind: "range".to_string(),
                threshold: None,
                range_low: Some(low),
                range_high: Some(high),
            })
        }
        _ => None,
    }
}

fn emit(app: &AppHandle, service: &MarketService) {
    let state = service.state();
    let _ = app.emit("market:state-changed", state);
}

#[tauri::command]
pub fn market_get_state(state: State<'_, AppState>) -> MarketState {
    state.market.state()
}

#[tauri::command]
pub async fn market_add_watch(
    app: AppHandle,
    state: State<'_, AppState>,
    code: String,
    position: Option<MarketPosition>,
) -> Result<Value, String> {
    let trimmed = code.trim().to_string();
    let is_cn = trimmed.len() == 6 && trimmed.chars().all(|ch| ch.is_ascii_digit());
    let normalized = if is_cn {
        normalize_code(&trimmed)
    } else {
        normalize_us_symbol(&trimmed)
    };
    let Some((pure, symbol, market)) = normalized else {
        return Ok(json!({ "ok": false, "reason": "invalid-code" }));
    };
    if state.market.store.has(&symbol) {
        return Ok(json!({ "ok": false, "reason": "duplicate" }));
    }
    let quotes = fetch_quotes(std::slice::from_ref(&symbol), market == "us").await;
    let quotes = match quotes {
        Ok(quotes) => quotes,
        Err(_) => return Ok(json!({ "ok": false, "reason": "unavailable" })),
    };
    let Some(quote) = quotes.first() else {
        return Ok(json!({ "ok": false, "reason": "not-found" }));
    };
    if quote.missing || quote.name.is_empty() {
        return Ok(json!({ "ok": false, "reason": "not-found" }));
    }
    let item = state.market.store.add_watch(
        &pure,
        &symbol,
        &market,
        &quote.name,
        normalize_position(
            position.as_ref().map(|p| p.shares),
            position.as_ref().map(|p| p.cost),
        ),
    );
    emit(&app, &state.market);
    Ok(json!({ "ok": true, "item": item }))
}

#[tauri::command]
pub fn market_update_position(
    app: AppHandle,
    state: State<'_, AppState>,
    symbol: String,
    position: MarketPosition,
) -> Option<WatchItem> {
    let item = state.market.store.update_position(&symbol, &position);
    emit(&app, &state.market);
    item
}

#[tauri::command]
pub fn market_remove_watch(
    app: AppHandle,
    state: State<'_, AppState>,
    symbol: String,
) -> Vec<WatchItem> {
    let items = state.market.store.remove_watch(&symbol);
    emit(&app, &state.market);
    items
}

#[tauri::command]
pub fn market_add_alert(
    app: AppHandle,
    state: State<'_, AppState>,
    draft: Value,
) -> Option<PriceAlert> {
    let parsed = parse_alert_draft(&draft)?;
    let alert = state.market.alerts.create(&parsed);
    emit(&app, &state.market);
    Some(alert)
}

#[tauri::command]
pub fn market_remove_alert(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Vec<PriceAlert> {
    state.market.alerts.remove(&id);
    emit(&app, &state.market);
    state.market.alerts.get_all()
}

#[tauri::command]
pub fn market_set_alert_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Option<PriceAlert> {
    let alert = state.market.alerts.set_enabled(&id, enabled);
    emit(&app, &state.market);
    alert
}

#[tauri::command]
pub async fn market_refresh_now(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let watchlist = state.market.store.get_watchlist();
    let cn_symbols: Vec<String> = CN_INDEX_SYMBOLS
        .iter()
        .map(|symbol| symbol.to_string())
        .chain(
            watchlist
                .iter()
                .filter(|item| item.market != "us")
                .map(|item| item.symbol.clone()),
        )
        .collect();
    let us_symbols: Vec<String> = US_INDEX_SYMBOLS
        .iter()
        .map(|symbol| symbol.to_string())
        .chain(
            watchlist
                .iter()
                .filter(|item| item.market == "us")
                .map(|item| item.symbol.clone()),
        )
        .collect();
    let now = now_ms();
    if let Ok(quotes) = fetch_quotes(&cn_symbols, false).await {
        state
            .market
            .update_side(false, quotes.clone(), now, is_cn_trading_time(now));
        state
            .market
            .evaluate_alerts(&quotes, is_cn_trading_time(now), &app);
    }
    if let Ok(quotes) = fetch_quotes(&us_symbols, true).await {
        state
            .market
            .update_side(true, quotes.clone(), now, is_us_open(now));
        state.market.evaluate_alerts(&quotes, is_us_open(now), &app);
    }
    emit(&app, &state.market);
    Ok(())
}

#[tauri::command]
pub fn market_set_paused(app: AppHandle, state: State<'_, AppState>, paused: bool) {
    state.market.store.set_paused(paused);
    emit(&app, &state.market);
}

#[tauri::command]
pub fn market_set_last_page(app: AppHandle, state: State<'_, AppState>, page: String) {
    state.market.store.set_last_page(&page);
    emit(&app, &state.market);
}

#[tauri::command]
pub fn market_set_region(app: AppHandle, state: State<'_, AppState>, region: String) {
    state.market.store.set_region(&region);
    emit(&app, &state.market);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tencent_quote() {
        let text = "v_sh600519=\"1~贵州茅台~600519~1500.00~1480.00~1490.00~1~2~3~4~5~6~7~8~9~10~11~12~13~14~15~16~17~18~19~20~21~22~23~24~25~26~27~28~29~30~123456789~1510.00~1470.00~100~200~300~400~5000.00~20260302093000\";";
        let quotes = parse_quote_response(text, &["sh600519".to_string()], false);
        assert_eq!(quotes.len(), 1);
        let quote = &quotes[0];
        assert_eq!(quote.name, "贵州茅台");
        assert_eq!(quote.price, Some(1500.0));
        assert_eq!(quote.prev_close, Some(1480.0));
        assert!((quote.change.unwrap() - 20.0).abs() < 0.0001);
        assert_eq!(quote.quote_time.as_deref(), Some("09:30:00"));
        assert!(!quote.missing);
    }

    #[test]
    fn missing_symbol_is_aligned() {
        let quotes = parse_quote_response("", &["sh600519".to_string()], false);
        assert_eq!(quotes.len(), 1);
        assert!(quotes[0].missing);
        assert_eq!(quotes[0].symbol, "sh600519");
    }

    #[test]
    fn alert_matching() {
        let above = PriceAlert {
            id: "1".into(),
            symbol: "sh600519".into(),
            name: "贵州茅台".into(),
            kind: "above".into(),
            threshold: Some(1500.0),
            range_low: None,
            range_high: None,
            enabled: true,
            created_at: 0,
            last_triggered_at: None,
        };
        assert!(matches_alert(&above, 1500.0));
        assert!(!matches_alert(&above, 1499.0));
        let range = PriceAlert {
            kind: "range".into(),
            threshold: None,
            range_low: Some(10.0),
            range_high: Some(20.0),
            ..above
        };
        assert!(matches_alert(&range, 15.0));
        assert!(!matches_alert(&range, 21.0));
    }

    #[test]
    fn cn_next_open_labels() {
        let now = chrono::Local
            .with_ymd_and_hms(2026, 3, 2, 10, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert!(is_cn_trading_time(now));
        let (at, _, reason) = next_cn_open(now);
        assert!(at > now);
        assert_eq!(reason, "已收盘");
    }
}
