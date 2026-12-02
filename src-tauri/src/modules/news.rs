use crate::db::Db;
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

pub const NEWS_ENDPOINT: &str = "https://news.orz.ai/api/v1/dailynews/?platform=";

pub const PLATFORMS: [(&str, &str); 22] = [
    ("baidu", "百度热搜"),
    ("shaoshupai", "少数派"),
    ("weibo", "微博热搜"),
    ("zhihu", "知乎热榜"),
    ("36kr", "36氪"),
    ("52pojie", "吾爱破解"),
    ("bilibili", "哔哩哔哩"),
    ("douban", "豆瓣"),
    ("hupu", "虎扑"),
    ("tieba", "百度贴吧"),
    ("juejin", "掘金"),
    ("douyin", "抖音"),
    ("v2ex", "V2EX"),
    ("jinritoutiao", "今日头条"),
    ("tenxunwang", "腾讯网"),
    ("stackoverflow", "Stack Overflow"),
    ("github", "GitHub Trending"),
    ("hackernews", "Hacker News"),
    ("sina_finance", "新浪财经"),
    ("eastmoney", "东方财富"),
    ("xueqiu", "雪球"),
    ("cls", "财联社"),
];

pub const DEFAULT_PLATFORMS: [&str; 4] = ["baidu", "weibo", "zhihu", "36kr"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsItem {
    pub title: String,
    pub url: String,
    pub content: String,
    pub publish_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsSection {
    pub platform: String,
    pub items: Vec<NewsItem>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsState {
    pub selected: Vec<String>,
    pub sections: Vec<NewsSection>,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct NewsStore {
    pub db: Arc<Db>,
}

impl NewsStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn get_platforms(&self) -> Vec<String> {
        let value = self
            .db
            .read_setting("newsPlatforms")
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        normalize_platforms(value.as_ref())
    }

    pub fn set_platforms(&self, value: &Value) -> Vec<String> {
        let platforms = normalize_platforms(Some(value));
        let _ = self.db.write_setting(
            "newsPlatforms",
            &serde_json::to_string(&platforms).unwrap_or_else(|_| "[]".into()),
        );
        platforms
    }
}

pub fn normalize_platforms(value: Option<&Value>) -> Vec<String> {
    let Some(items) = value.and_then(|value| value.as_array()) else {
        return DEFAULT_PLATFORMS.iter().map(|id| id.to_string()).collect();
    };
    let chosen: std::collections::HashSet<&str> = items
        .iter()
        .filter_map(|item| item.as_str())
        .filter(|item| PLATFORMS.iter().any(|(id, _)| id == item))
        .collect();
    let ordered: Vec<String> = PLATFORMS
        .iter()
        .filter(|(id, _)| chosen.contains(id))
        .map(|(id, _)| id.to_string())
        .collect();
    if ordered.is_empty() {
        DEFAULT_PLATFORMS.iter().map(|id| id.to_string()).collect()
    } else {
        ordered
    }
}

fn parse_section(platform: &str, payload: &Value) -> NewsSection {
    let format_error = "返回数据格式异常".to_string();
    let Some(record) = payload.as_object() else {
        return NewsSection {
            platform: platform.to_string(),
            items: Vec::new(),
            error: Some(format_error),
        };
    };
    let status_ok = record
        .get("status")
        .map(|value| value.as_str() == Some("200") || value.as_i64() == Some(200))
        .unwrap_or(false);
    let Some(items) = record.get("data").and_then(|value| value.as_array()) else {
        return NewsSection {
            platform: platform.to_string(),
            items: Vec::new(),
            error: Some(format_error),
        };
    };
    if !status_ok {
        return NewsSection {
            platform: platform.to_string(),
            items: Vec::new(),
            error: Some(format_error),
        };
    }
    let items = items
        .iter()
        .filter_map(|item| {
            let record = item.as_object()?;
            let title = record
                .get("title")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let url = record
                .get("url")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() || url.is_empty() {
                return None;
            }
            Some(NewsItem {
                title,
                url,
                content: record
                    .get("content")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string(),
                publish_time: record
                    .get("publish_time")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect();
    NewsSection {
        platform: platform.to_string(),
        items,
        error: None,
    }
}

async fn fetch_section(platform: &str) -> NewsSection {
    let client = reqwest::Client::new();
    let url = format!(
        "{}{}",
        NEWS_ENDPOINT,
        percent_encoding::utf8_percent_encode(platform, percent_encoding::NON_ALPHANUMERIC)
    );
    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) if error.is_timeout() => {
            return NewsSection {
                platform: platform.to_string(),
                items: Vec::new(),
                error: Some("请求超时".to_string()),
            }
        }
        Err(_) => {
            return NewsSection {
                platform: platform.to_string(),
                items: Vec::new(),
                error: Some("网络请求失败".to_string()),
            }
        }
    };
    if !response.status().is_success() {
        return NewsSection {
            platform: platform.to_string(),
            items: Vec::new(),
            error: Some(format!("请求失败（HTTP {}）", response.status())),
        };
    }
    match response.json::<Value>().await {
        Ok(payload) => parse_section(platform, &payload),
        Err(_) => NewsSection {
            platform: platform.to_string(),
            items: Vec::new(),
            error: Some("返回数据格式异常".to_string()),
        },
    }
}

async fn build_state(selected: Vec<String>) -> NewsState {
    let tasks = selected.iter().map(|platform| fetch_section(platform));
    let sections = futures_util::future::join_all(tasks).await;
    NewsState {
        selected,
        sections,
        updated_at: crate::models::now_ms(),
    }
}

#[tauri::command]
pub async fn news_get(state: State<'_, AppState>) -> Result<NewsState, String> {
    let selected = state.news.get_platforms();
    Ok(build_state(selected).await)
}

#[tauri::command]
pub async fn news_set_platforms(
    app: AppHandle,
    state: State<'_, AppState>,
    platforms: Value,
) -> Result<NewsState, String> {
    let selected = state.news.set_platforms(&platforms);
    let next = build_state(selected).await;
    let _ = app.emit("news:changed", next.clone());
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_normalization_uses_fixed_order() {
        let value = serde_json::json!(["zhihu", "unknown", "baidu", "zhihu"]);
        assert_eq!(normalize_platforms(Some(&value)), vec!["baidu", "zhihu"]);
        let fallback = normalize_platforms(None);
        assert_eq!(fallback, vec!["baidu", "weibo", "zhihu", "36kr"]);
    }

    #[test]
    fn parses_platform_section() {
        let payload = serde_json::json!({
            "status": "200",
            "data": [
                { "title": "标题", "url": "https://example.com", "content": "摘要", "publish_time": "2026-03-01" },
                { "title": "", "url": "https://example.com" }
            ]
        });
        let section = parse_section("baidu", &payload);
        assert!(section.error.is_none());
        assert_eq!(section.items.len(), 1);
        assert_eq!(section.items[0].title, "标题");
    }

    #[test]
    fn invalid_payload_reports_format_error() {
        let section = parse_section("weibo", &serde_json::json!({ "status": 500 }));
        assert_eq!(section.error.as_deref(), Some("返回数据格式异常"));
    }
}
