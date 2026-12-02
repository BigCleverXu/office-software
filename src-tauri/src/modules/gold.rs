use crate::db::Db;
use crate::models::{local_clock_seconds, now_ms};
use crate::state::AppState;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

pub const GOLD_ENDPOINT: &str = "https://hq.sinajs.cn/list=gds_AU9999,hf_XAU,fx_susdcnh";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoldQuote {
    pub symbol: String,
    pub name: String,
    pub price: Option<f64>,
    pub prev_close: Option<f64>,
    pub change: Option<f64>,
    pub change_percent: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub quote_time: Option<String>,
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoldHolding {
    pub grams: f64,
    pub cost_per_gram: f64,
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoldSnapshot {
    pub status: String,
    pub quotes: Vec<GoldQuote>,
    pub holding: GoldHolding,
    pub updated_at: Option<i64>,
    pub updated_at_label: Option<String>,
    pub failure_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoldState {
    pub snapshot: GoldSnapshot,
}

fn names(symbol: &str) -> (&'static str, &'static str) {
    match symbol {
        "au9999" => ("沪金 99", "元/克"),
        "xau" => ("伦敦金", "美元/盎司"),
        _ => ("离岸人民币", "CNH"),
    }
}

fn empty_quote(symbol: &str) -> GoldQuote {
    GoldQuote {
        symbol: symbol.to_string(),
        name: names(symbol).0.to_string(),
        price: None,
        prev_close: None,
        change: None,
        change_percent: None,
        open: None,
        high: None,
        low: None,
        quote_time: None,
        missing: true,
    }
}

fn round4(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}

fn to_finite(raw: Option<&String>) -> Option<f64> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

fn to_price(raw: Option<&String>) -> Option<f64> {
    to_finite(raw).filter(|value| *value > 0.0)
}

fn to_clock(raw: Option<&String>) -> Option<String> {
    let text = raw?.trim();
    let bytes = text.as_bytes();
    if bytes.len() == 8 && bytes[2] == b':' && bytes[5] == b':' {
        Some(text.to_string())
    } else {
        None
    }
}

fn diff(price: Option<f64>, prev: Option<f64>) -> (Option<f64>, Option<f64>) {
    match (price, prev) {
        (Some(price), Some(prev)) if prev != 0.0 => (
            Some(round4(price - prev)),
            Some(round4(((price - prev) / prev) * 100.0)),
        ),
        _ => (None, None),
    }
}

fn build_quote(symbol: &str, payload: Option<&Vec<String>>) -> GoldQuote {
    let Some(payload) = payload else {
        return empty_quote(symbol);
    };
    let at = |index: usize| payload.get(index);
    match symbol {
        "au9999" => {
            let price = to_price(at(0));
            let prev = to_price(at(7));
            let (change, percent) = diff(price, prev);
            GoldQuote {
                symbol: symbol.to_string(),
                name: payload
                    .get(13)
                    .map(|item| item.trim())
                    .filter(|item| !item.is_empty())
                    .unwrap_or_else(|| names(symbol).0)
                    .to_string(),
                price,
                prev_close: prev,
                change,
                change_percent: percent,
                open: to_price(at(8)),
                high: to_price(at(4)),
                low: to_price(at(5)),
                quote_time: to_clock(at(6)),
                missing: price.is_none(),
            }
        }
        "xau" => {
            let price = to_price(at(0));
            let prev = to_price(at(7)).or_else(|| to_price(at(1)));
            let (change, percent) = diff(price, prev);
            GoldQuote {
                symbol: symbol.to_string(),
                name: payload
                    .get(13)
                    .map(|item| item.trim())
                    .filter(|item| !item.is_empty())
                    .unwrap_or_else(|| names(symbol).0)
                    .to_string(),
                price,
                prev_close: prev,
                change,
                change_percent: percent,
                open: None,
                high: to_price(at(4)),
                low: to_price(at(5)),
                quote_time: to_clock(at(6)),
                missing: price.is_none(),
            }
        }
        _ => {
            let price = to_price(at(1));
            let change = to_finite(at(11)).map(round4);
            let percent = to_finite(at(10)).map(round4);
            let prev = match (price, change) {
                (Some(price), Some(change)) => Some(round4(price - change)),
                _ => None,
            };
            GoldQuote {
                symbol: symbol.to_string(),
                name: payload
                    .get(9)
                    .map(|item| item.trim())
                    .filter(|item| !item.is_empty())
                    .unwrap_or_else(|| names(symbol).0)
                    .to_string(),
                price,
                prev_close: prev,
                change,
                change_percent: percent,
                open: None,
                high: None,
                low: None,
                quote_time: to_clock(at(0)),
                missing: price.is_none(),
            }
        }
    }
}

pub fn parse_gold_response(text: &str) -> Vec<GoldQuote> {
    let mut by_symbol: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for line in text.split(['\r', '\n']) {
        let line = line.trim();
        let Some(position) = line.find("hq_str_") else {
            continue;
        };
        let rest = &line[position + 7..];
        let Some(equal) = rest.find('=') else {
            continue;
        };
        let code = rest[..equal].trim();
        let symbol = match code {
            "gds_AU9999" => "au9999",
            "hf_XAU" => "xau",
            "fx_susdcnh" => "cnh",
            _ => continue,
        };
        let Some(start) = rest.find('"') else {
            continue;
        };
        let Some(end) = rest.rfind('"') else {
            continue;
        };
        if end <= start {
            continue;
        }
        let payload = rest[start + 1..end]
            .split(',')
            .map(|item| item.to_string())
            .collect();
        by_symbol.insert(symbol.to_string(), payload);
    }
    ["au9999", "xau", "cnh"]
        .iter()
        .map(|symbol| build_quote(symbol, by_symbol.get(*symbol)))
        .collect()
}

async fn fetch_gold() -> Result<Vec<GoldQuote>, String> {
    let client = reqwest::Client::new();
    let response = client
        .get(GOLD_ENDPOINT)
        .header("Referer", "https://finance.sina.com.cn")
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        )
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("金价请求失败：HTTP {}", response.status()));
    }
    let bytes = response.bytes().await.map_err(|error| error.to_string())?;
    let (text, _, _) = encoding_rs::GBK.decode(&bytes);
    Ok(parse_gold_response(&text))
}

#[derive(Clone)]
pub struct GoldStore {
    pub db: Arc<Db>,
}

impl GoldStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn get_holding(&self) -> GoldHolding {
        let conn = self.db.conn();
        let row: Option<(f64, f64, i64)> = conn
            .query_row(
                "SELECT grams, cost, updated_at FROM gold_holding WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .ok();
        match row {
            Some((grams, cost, updated_at)) => GoldHolding {
                grams: if grams.is_finite() && (0.0..=1e6).contains(&grams) {
                    grams
                } else {
                    0.0
                },
                cost_per_gram: if cost.is_finite() && (0.0..=1e6).contains(&cost) {
                    cost
                } else {
                    0.0
                },
                updated_at: if updated_at > 0 {
                    Some(updated_at)
                } else {
                    None
                },
            },
            None => GoldHolding {
                grams: 0.0,
                cost_per_gram: 0.0,
                updated_at: None,
            },
        }
    }

    pub fn update_holding(&self, grams: f64, cost: f64) -> Option<GoldHolding> {
        if !grams.is_finite()
            || !(0.0..=1e6).contains(&grams)
            || !cost.is_finite()
            || !(0.0..=1e6).contains(&cost)
        {
            return None;
        }
        let updated_at = now_ms();
        let _ = self.db.conn().execute(
            "INSERT OR REPLACE INTO gold_holding (id, grams, cost, updated_at) VALUES (1, ?, ?, ?)",
            rusqlite::params![grams, cost, updated_at],
        );
        Some(GoldHolding {
            grams,
            cost_per_gram: cost,
            updated_at: Some(updated_at),
        })
    }
}

pub struct GoldService {
    pub store: GoldStore,
    snapshot: Mutex<GoldSnapshot>,
}

impl GoldService {
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            store: GoldStore::new(db),
            snapshot: Mutex::new(GoldSnapshot {
                status: "loading".to_string(),
                quotes: ["au9999", "xau", "cnh"]
                    .iter()
                    .map(|symbol| empty_quote(symbol))
                    .collect(),
                holding: GoldHolding {
                    grams: 0.0,
                    cost_per_gram: 0.0,
                    updated_at: None,
                },
                updated_at: None,
                updated_at_label: None,
                failure_count: 0,
            }),
        }
    }

    pub fn state(&self) -> GoldState {
        let mut snapshot = self.snapshot.lock().clone();
        snapshot.holding = self.store.get_holding();
        GoldState { snapshot }
    }

    fn apply(&self, quotes: Vec<GoldQuote>, at: i64) {
        let mut snapshot = self.snapshot.lock();
        snapshot.quotes = quotes;
        snapshot.updated_at = Some(at);
        snapshot.updated_at_label = local_clock_seconds(at);
        snapshot.failure_count = 0;
        snapshot.status = "ok".to_string();
    }

    fn fail(&self) {
        let mut snapshot = self.snapshot.lock();
        snapshot.failure_count += 1;
        snapshot.status = "failed".to_string();
    }
}

pub fn start_scheduler(app: AppHandle, service: Arc<GoldService>) {
    tauri::async_runtime::spawn(async move {
        loop {
            match fetch_gold().await {
                Ok(quotes) => {
                    service.apply(quotes, now_ms());
                    let _ = app.emit("gold:state-changed", service.state());
                }
                Err(_) => {
                    service.fail();
                    let _ = app.emit("gold:state-changed", service.state());
                }
            }
            let failures = service.snapshot.lock().failure_count;
            let interval = if failures >= 3 { 30_000 } else { 10_000 };
            tokio::time::sleep(std::time::Duration::from_millis(interval)).await;
        }
    });
}

#[tauri::command]
pub fn gold_get_state(app: AppHandle, state: State<'_, AppState>) -> GoldState {
    let _ = &app;
    state.gold.state()
}

#[tauri::command]
pub fn gold_update_holding(
    app: AppHandle,
    state: State<'_, AppState>,
    holding: GoldHoldingInput,
) -> Option<GoldHolding> {
    let updated = state
        .gold
        .store
        .update_holding(holding.grams, holding.cost_per_gram);
    let _ = app.emit("gold:state-changed", state.gold.state());
    updated
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoldHoldingInput {
    pub grams: f64,
    pub cost_per_gram: f64,
}

#[tauri::command]
pub async fn gold_refresh_now(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(quotes) = fetch_gold().await {
        state.gold.apply(quotes, now_ms());
    }
    let _ = app.emit("gold:state-changed", state.gold.state());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sina_gold_response() {
        let text = "var hq_str_gds_AU9999=\"780.50,0,0,0,790.00,770.00,15:30:00,775.00,776.00,0,0,0,0,沪金99\";\nvar hq_str_hf_XAU=\"2650.50,2640.00,0,0,2660.00,2630.00,15:30:00,2645.00,0,0,0,0,0,伦敦金\";\nvar hq_str_fx_susdcnh=\"15:30:00,7.2500,7.2600,0,0,0,0,0,0,美元人民币,0.0100,0.14,0,0\";";
        let quotes = parse_gold_response(text);
        assert_eq!(quotes.len(), 3);
        assert_eq!(quotes[0].symbol, "au9999");
        assert_eq!(quotes[0].price, Some(780.5));
        assert_eq!(quotes[0].prev_close, Some(775.0));
        assert_eq!(quotes[1].symbol, "xau");
        assert_eq!(quotes[2].symbol, "cnh");
        assert_eq!(quotes[2].price, Some(7.25));
    }

    #[test]
    fn missing_gold_payload_returns_empty() {
        let quotes = parse_gold_response("");
        assert_eq!(quotes.len(), 3);
        assert!(quotes.iter().all(|quote| quote.missing));
    }
}
