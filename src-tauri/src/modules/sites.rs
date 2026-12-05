use crate::db::Db;
use crate::models::{normalize_browser_id, normalize_profile_id, now_ms};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

const INVALID_URL_ERROR: &str = "请输入 http / https 开头的网址";
const SITE_NOT_FOUND_ERROR: &str = "站点不存在";
const EMPTY_GROUP_NAME_ERROR: &str = "请输入编组名称";
const EMPTY_GROUP_SITES_ERROR: &str = "请至少选择一个网站";
const GROUP_NOT_FOUND_ERROR: &str = "编组不存在";
const SYSTEM_BROWSER_ID: &str = "system";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSiteTarget {
    pub browser_id: String,
    pub profile_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSite {
    pub id: String,
    pub name: String,
    pub url: String,
    pub targets: Vec<QuickSiteTarget>,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSiteDraft {
    #[serde(default)]
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub targets: Vec<QuickSiteTarget>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSiteGroup {
    pub id: String,
    pub name: String,
    pub site_ids: Vec<String>,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSiteGroupDraft {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub site_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserProfile {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedBrowser {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub executable: String,
    pub profiles: Vec<BrowserProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserScanResult {
    pub browsers: Vec<DetectedBrowser>,
}

// ---------------- URL 规整 ----------------

pub fn normalize_site_url(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return String::new();
    }
    let candidate = if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else if let Some(index) = trimmed.find(':') {
        let scheme = trimmed[..index].to_lowercase();
        if scheme
            .chars()
            .all(|ch| ch.is_ascii_alphabetic() || ch.is_ascii_digit() || "+.-".contains(ch))
            && trimmed[..index]
                .chars()
                .next()
                .map(|ch| ch.is_ascii_alphabetic())
                .unwrap_or(false)
        {
            if scheme == "http" || scheme == "https" {
                trimmed.to_string()
            } else if trimmed[index + 1..]
                .split(['/', '?', '#'])
                .next()
                .map(|port| !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()))
                .unwrap_or(false)
            {
                format!("https://{trimmed}")
            } else {
                return String::new();
            }
        } else {
            format!("https://{trimmed}")
        }
    } else {
        format!("https://{trimmed}")
    };
    let Ok(parsed) = url::Url::parse(&candidate) else {
        return String::new();
    };
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return String::new();
    }
    if parsed.host_str().unwrap_or("").is_empty() {
        return String::new();
    }
    parsed.to_string()
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_string))
        .unwrap_or_default()
}

pub fn normalize_site_name(value: &str, url: &str) -> String {
    let trimmed: String = value.trim().chars().take(20).collect();
    if !trimmed.is_empty() {
        return trimmed;
    }
    host_of(url)
        .trim_start_matches("www.")
        .chars()
        .take(20)
        .collect()
}

fn normalize_targets(value: Option<&Value>) -> Vec<QuickSiteTarget> {
    let Some(items) = value.and_then(|value| value.as_array()) else {
        return vec![QuickSiteTarget {
            browser_id: SYSTEM_BROWSER_ID.to_string(),
            profile_id: String::new(),
        }];
    };
    let mut targets = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        let Some(record) = item.as_object() else {
            continue;
        };
        let browser_id = normalize_browser_id(
            record
                .get("browserId")
                .and_then(|value| value.as_str())
                .unwrap_or(SYSTEM_BROWSER_ID),
        );
        let profile_id = normalize_profile_id(
            record
                .get("profileId")
                .and_then(|value| value.as_str())
                .unwrap_or(""),
            &browser_id,
        );
        let key = format!("{browser_id}:{profile_id}");
        if seen.insert(key) {
            targets.push(QuickSiteTarget {
                browser_id,
                profile_id,
            });
        }
    }
    if targets.is_empty() {
        targets.push(QuickSiteTarget {
            browser_id: SYSTEM_BROWSER_ID.to_string(),
            profile_id: String::new(),
        });
    }
    targets
}

fn parse_targets_column(targets: &str, browser_id: &str, profile_id: &str) -> Vec<QuickSiteTarget> {
    if let Ok(value) = serde_json::from_str::<Value>(targets) {
        if value
            .as_array()
            .map(|items| !items.is_empty())
            .unwrap_or(false)
        {
            return normalize_targets(Some(&value));
        }
    }
    normalize_targets(Some(&json!([{
        "browserId": normalize_browser_id(browser_id),
        "profileId": profile_id
    }])))
}

fn site_from_row(row: &rusqlite::Row<'_>) -> Option<QuickSite> {
    let url = normalize_site_url(row.get::<_, String>("url").ok()?.as_str());
    if url.is_empty() {
        return None;
    }
    let name: String = row.get("name").ok().unwrap_or_default();
    let targets_text: String = row.get("targets").ok().unwrap_or_default();
    let browser_id: String = row.get("browser_id").ok().unwrap_or_default();
    let profile_id: String = row.get("profile_id").ok().unwrap_or_default();
    Some(QuickSite {
        id: row.get("id").ok()?,
        name: normalize_site_name(&name, &url),
        url,
        targets: parse_targets_column(&targets_text, &browser_id, &profile_id),
        sort_order: row.get("sort_order").ok()?,
        created_at: row.get("created_at").ok()?,
        updated_at: row.get("updated_at").ok()?,
    })
}

fn group_from_row(
    row: &rusqlite::Row<'_>,
    existing: &std::collections::HashSet<String>,
) -> QuickSiteGroup {
    let site_ids: Vec<String> = row
        .get::<_, String>("site_ids")
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|id| existing.contains(id))
        .collect();
    QuickSiteGroup {
        id: row.get("id").unwrap_or_default(),
        name: row
            .get::<_, String>("name")
            .unwrap_or_default()
            .trim()
            .chars()
            .take(20)
            .collect(),
        site_ids,
        sort_order: row.get("sort_order").unwrap_or(0),
        created_at: row.get("created_at").unwrap_or(0),
        updated_at: row.get("updated_at").unwrap_or(0),
    }
}

#[derive(Clone)]
pub struct QuickSiteStore {
    pub db: Arc<Db>,
}

impl QuickSiteStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn get_by_id(&self, id: &str) -> Option<QuickSite> {
        self.db
            .conn()
            .query_row("SELECT * FROM quick_sites WHERE id = ?", [id], |row| {
                Ok(site_from_row(row))
            })
            .ok()
            .flatten()
    }

    pub fn get_all(&self) -> Vec<QuickSite> {
        let conn = self.db.conn();
        let Ok(mut statement) =
            conn.prepare("SELECT * FROM quick_sites ORDER BY sort_order ASC, created_at ASC")
        else {
            return Vec::new();
        };
        let result = match statement.query_map([], |row| Ok(site_from_row(row))) {
            Ok(iter) => iter.filter_map(|row| row.ok()).flatten().collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    fn next_sort(&self) -> i64 {
        self.db
            .conn()
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM quick_sites",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0)
    }

    pub fn create(&self, draft: &QuickSiteDraft) -> Value {
        let url = normalize_site_url(&draft.url);
        if url.is_empty() {
            return json!({ "ok": false, "error": INVALID_URL_ERROR });
        }
        let targets = normalize_targets(serde_json::to_value(&draft.targets).ok().as_ref());
        let first = targets.first().cloned().unwrap_or(QuickSiteTarget {
            browser_id: SYSTEM_BROWSER_ID.to_string(),
            profile_id: String::new(),
        });
        let now = now_ms();
        let site = QuickSite {
            id: uuid::Uuid::new_v4().to_string(),
            name: normalize_site_name(&draft.name, &url),
            url,
            targets,
            sort_order: self.next_sort(),
            created_at: now,
            updated_at: now,
        };
        let _ = self.db.conn().execute(
            r#"INSERT INTO quick_sites (
                id, name, url, browser_id, profile_id, targets, sort_order, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            rusqlite::params![
                site.id,
                site.name,
                site.url,
                first.browser_id,
                first.profile_id,
                serde_json::to_string(&site.targets).unwrap_or_else(|_| "[]".into()),
                site.sort_order,
                site.created_at,
                site.updated_at
            ],
        );
        json!({ "ok": true, "site": site })
    }

    pub fn update(&self, id: &str, draft: &QuickSiteDraft) -> Value {
        let Some(current) = self.get_by_id(id) else {
            return json!({ "ok": false, "error": SITE_NOT_FOUND_ERROR });
        };
        let url = normalize_site_url(&draft.url);
        if url.is_empty() {
            return json!({ "ok": false, "error": INVALID_URL_ERROR });
        }
        let targets = normalize_targets(serde_json::to_value(&draft.targets).ok().as_ref());
        let first = targets.first().cloned().unwrap_or(QuickSiteTarget {
            browser_id: SYSTEM_BROWSER_ID.to_string(),
            profile_id: String::new(),
        });
        let site = QuickSite {
            name: normalize_site_name(&draft.name, &url),
            url,
            targets,
            updated_at: now_ms(),
            ..current
        };
        let _ = self.db.conn().execute(
            r#"UPDATE quick_sites SET name = ?, url = ?, browser_id = ?, profile_id = ?,
               targets = ?, updated_at = ? WHERE id = ?"#,
            rusqlite::params![
                site.name,
                site.url,
                first.browser_id,
                first.profile_id,
                serde_json::to_string(&site.targets).unwrap_or_else(|_| "[]".into()),
                site.updated_at,
                id
            ],
        );
        json!({ "ok": true, "site": site })
    }

    pub fn remove(&self, id: &str) {
        let _ = self
            .db
            .conn()
            .execute("DELETE FROM quick_sites WHERE id = ?", [id]);
    }
}

#[derive(Clone)]
pub struct QuickSiteGroupStore {
    pub db: Arc<Db>,
}

impl QuickSiteGroupStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    fn existing_site_ids(&self) -> std::collections::HashSet<String> {
        let conn = self.db.conn();
        let Ok(mut statement) = conn.prepare("SELECT id FROM quick_sites") else {
            return std::collections::HashSet::new();
        };
        let result = match statement.query_map([], |row| row.get::<_, String>(0)) {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => std::collections::HashSet::new(),
        };
        result
    }

    pub fn get_all(&self) -> Vec<QuickSiteGroup> {
        let existing = self.existing_site_ids();
        let conn = self.db.conn();
        let Ok(mut statement) =
            conn.prepare("SELECT * FROM quick_site_groups ORDER BY sort_order ASC, created_at ASC")
        else {
            return Vec::new();
        };
        let result = match statement.query_map([], |row| Ok(group_from_row(row, &existing))) {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    pub fn get_by_id(&self, id: &str) -> Option<QuickSiteGroup> {
        let existing = self.existing_site_ids();
        self.db
            .conn()
            .query_row(
                "SELECT * FROM quick_site_groups WHERE id = ?",
                [id],
                |row| Ok(group_from_row(row, &existing)),
            )
            .ok()
    }

    fn next_sort(&self) -> i64 {
        self.db
            .conn()
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM quick_site_groups",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0)
    }

    fn normalize_draft(
        &self,
        draft: &QuickSiteGroupDraft,
        existing: &std::collections::HashSet<String>,
    ) -> Result<(String, Vec<String>), String> {
        let name: String = draft.name.trim().chars().take(20).collect();
        if name.is_empty() {
            return Err(EMPTY_GROUP_NAME_ERROR.to_string());
        }
        let mut site_ids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for id in &draft.site_ids {
            let id = id.trim().to_string();
            if id.is_empty() || !existing.contains(&id) || !seen.insert(id.clone()) {
                continue;
            }
            site_ids.push(id);
        }
        if site_ids.is_empty() {
            return Err(EMPTY_GROUP_SITES_ERROR.to_string());
        }
        Ok((name, site_ids))
    }

    pub fn create(&self, draft: &QuickSiteGroupDraft) -> Value {
        let existing = self.existing_site_ids();
        let (name, site_ids) = match self.normalize_draft(draft, &existing) {
            Ok(value) => value,
            Err(error) => return json!({ "ok": false, "error": error }),
        };
        let now = now_ms();
        let group = QuickSiteGroup {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            site_ids,
            sort_order: self.next_sort(),
            created_at: now,
            updated_at: now,
        };
        let _ = self.db.conn().execute(
            "INSERT INTO quick_site_groups (id, name, site_ids, sort_order, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
            rusqlite::params![
                group.id,
                group.name,
                serde_json::to_string(&group.site_ids).unwrap_or_else(|_| "[]".into()),
                group.sort_order,
                group.created_at,
                group.updated_at
            ],
        );
        json!({ "ok": true, "group": group })
    }

    pub fn update(&self, id: &str, draft: &QuickSiteGroupDraft) -> Value {
        let Some(current) = self.get_by_id(id) else {
            return json!({ "ok": false, "error": GROUP_NOT_FOUND_ERROR });
        };
        let existing = self.existing_site_ids();
        let (name, site_ids) = match self.normalize_draft(draft, &existing) {
            Ok(value) => value,
            Err(error) => return json!({ "ok": false, "error": error }),
        };
        let group = QuickSiteGroup {
            name,
            site_ids,
            updated_at: now_ms(),
            ..current
        };
        let _ = self.db.conn().execute(
            "UPDATE quick_site_groups SET name = ?, site_ids = ?, updated_at = ? WHERE id = ?",
            rusqlite::params![
                group.name,
                serde_json::to_string(&group.site_ids).unwrap_or_else(|_| "[]".into()),
                group.updated_at,
                id
            ],
        );
        json!({ "ok": true, "group": group })
    }

    pub fn remove(&self, id: &str) {
        let _ = self
            .db
            .conn()
            .execute("DELETE FROM quick_site_groups WHERE id = ?", [id]);
    }
}

// ---------------- 浏览器探测 ----------------

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn chromium_profiles(user_data: &Path) -> Vec<BrowserProfile> {
    let path = user_data.join("Local State");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(info) = value
        .get("profile")
        .and_then(|value| value.get("info_cache"))
        .and_then(|value| value.as_object())
    else {
        return Vec::new();
    };
    let mut profiles = Vec::new();
    for (key, raw) in info {
        if !user_data.join(key).exists() {
            continue;
        }
        let name = raw
            .get("name")
            .and_then(|value| value.as_str())
            .or_else(|| raw.get("gaia_name").and_then(|value| value.as_str()))
            .unwrap_or(key)
            .to_string();
        profiles.push(BrowserProfile {
            id: key.clone(),
            name,
        });
    }
    profiles.sort_by(|left, right| {
        if left.id == "Default" {
            std::cmp::Ordering::Less
        } else if right.id == "Default" {
            std::cmp::Ordering::Greater
        } else {
            left.name.cmp(&right.name)
        }
    });
    profiles
}

fn firefox_profiles(ini: &Path) -> Vec<BrowserProfile> {
    let Ok(text) = std::fs::read_to_string(ini) else {
        return Vec::new();
    };
    let base = ini.parent().unwrap_or(Path::new("."));
    let mut profiles = Vec::new();
    let mut current: Option<(Option<String>, String, bool)> = None;
    let flush = |current: &mut Option<(Option<String>, String, bool)>,
                 profiles: &mut Vec<(bool, BrowserProfile)>| {
        if let Some((name, path, is_default)) = current.take() {
            if path.is_empty() {
                return;
            }
            let resolved = if Path::new(&path).is_absolute() {
                PathBuf::from(&path)
            } else {
                base.join(&path)
            };
            let label = name.unwrap_or_else(|| {
                resolved
                    .file_name()
                    .map(|value| value.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.clone())
            });
            profiles.push((
                is_default,
                BrowserProfile {
                    id: resolved.to_string_lossy().to_string(),
                    name: label,
                },
            ));
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            flush(&mut current, &mut profiles);
            let section = line[1..line.len() - 1].trim().to_lowercase();
            if section.starts_with("profile") {
                current = Some((None, String::new(), false));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Some(section) = current.as_mut() else {
            continue;
        };
        match key.trim().to_lowercase().as_str() {
            "name" => section.0 = Some(value.trim().to_string()),
            "path" => section.1 = value.trim().to_string(),
            "default" => {
                section.2 = value.trim() == "1" || value.trim().eq_ignore_ascii_case("true")
            }
            _ => {}
        }
    }
    flush(&mut current, &mut profiles);
    profiles.sort_by_key(|profile| std::cmp::Reverse(profile.0));
    profiles.into_iter().map(|(_, profile)| profile).collect()
}

pub fn detect_browsers() -> Vec<DetectedBrowser> {
    let home = home_dir();
    let mut browsers = vec![DetectedBrowser {
        id: SYSTEM_BROWSER_ID.to_string(),
        name: "系统默认浏览器".to_string(),
        kind: "system".to_string(),
        executable: String::new(),
        profiles: Vec::new(),
    }];
    #[cfg(target_os = "macos")]
    {
        let apps = PathBuf::from("/Applications");
        let candidates = [
            (
                "chrome",
                "Google Chrome",
                "chromium",
                "Google Chrome.app/Contents/MacOS/Google Chrome",
                "Google/Chrome",
            ),
            (
                "edge",
                "Microsoft Edge",
                "chromium",
                "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
                "Microsoft Edge",
            ),
            (
                "firefox",
                "Firefox",
                "firefox",
                "Firefox.app/Contents/MacOS/firefox",
                "Firefox",
            ),
            (
                "brave",
                "Brave",
                "chromium",
                "Brave Browser.app/Contents/MacOS/Brave Browser",
                "BraveSoftware/Brave-Browser",
            ),
            (
                "vivaldi",
                "Vivaldi",
                "chromium",
                "Vivaldi.app/Contents/MacOS/Vivaldi",
                "Vivaldi",
            ),
            (
                "opera",
                "Opera",
                "chromium",
                "Opera.app/Contents/MacOS/Opera",
                "com.operasoftware.Opera",
            ),
            (
                "safari",
                "Safari",
                "safari",
                "Safari.app/Contents/MacOS/Safari",
                "",
            ),
        ];
        for (id, name, kind, relative, data_relative) in candidates {
            let executable = apps.join(relative);
            if !executable.exists() {
                continue;
            }
            let profiles = if kind == "chromium" && !data_relative.is_empty() {
                chromium_profiles(&home.join("Library/Application Support").join(data_relative))
            } else if kind == "firefox" {
                firefox_profiles(&home.join("Library/Application Support/Firefox/profiles.ini"))
            } else {
                Vec::new()
            };
            browsers.push(DetectedBrowser {
                id: id.to_string(),
                name: name.to_string(),
                kind: kind.to_string(),
                executable: executable.to_string_lossy().to_string(),
                profiles,
            });
        }
    }
    #[cfg(target_os = "windows")]
    {
        let program_files =
            std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let candidates = [
            (
                "chrome",
                "Google Chrome",
                "chromium",
                format!("{program_files}\\Google\\Chrome\\Application\\chrome.exe"),
                format!("{local}\\Google\\Chrome\\User Data"),
            ),
            (
                "edge",
                "Microsoft Edge",
                "chromium",
                format!("{program_files}\\Microsoft\\Edge\\Application\\msedge.exe"),
                format!("{local}\\Microsoft\\Edge\\User Data"),
            ),
            (
                "firefox",
                "Firefox",
                "firefox",
                format!("{program_files}\\Mozilla Firefox\\firefox.exe"),
                String::new(),
            ),
            (
                "brave",
                "Brave",
                "chromium",
                format!("{program_files}\\BraveSoftware\\Brave-Browser\\Application\\brave.exe"),
                format!("{local}\\BraveSoftware\\Brave-Browser\\User Data"),
            ),
            (
                "vivaldi",
                "Vivaldi",
                "chromium",
                format!("{local}\\Vivaldi\\Application\\vivaldi.exe"),
                format!("{local}\\Vivaldi\\User Data"),
            ),
        ];
        for (id, name, kind, executable, data) in candidates {
            let path = PathBuf::from(&executable);
            if !path.exists() {
                continue;
            }
            let profiles = if kind == "chromium" && !data.is_empty() {
                chromium_profiles(Path::new(&data))
            } else if kind == "firefox" {
                firefox_profiles(&home.join("AppData/Roaming/Mozilla/Firefox/profiles.ini"))
            } else {
                Vec::new()
            };
            browsers.push(DetectedBrowser {
                id: id.to_string(),
                name: name.to_string(),
                kind: kind.to_string(),
                executable,
                profiles,
            });
        }
    }
    browsers
}

// ---------------- 打开 ----------------

fn spawn_detached(command: &str, args: &[String]) -> bool {
    std::process::Command::new(command)
        .args(args)
        .spawn()
        .is_ok()
}

fn open_url_system(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        spawn_detached("open", &[url.to_string()])
    }
    #[cfg(target_os = "windows")]
    {
        spawn_detached(
            "cmd",
            &["/C".into(), "start".into(), "".into(), url.to_string()],
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        spawn_detached("xdg-open", &[url.to_string()])
    }
}

fn launch_batch(
    browser: &DetectedBrowser,
    profile_id: &str,
    urls: &[String],
) -> (i64, i64, Option<String>) {
    if browser.id == SYSTEM_BROWSER_ID || browser.kind == "system" {
        let mut opened = 0;
        let mut failed = 0;
        for url in urls {
            if open_url_system(url) {
                opened += 1;
            } else {
                failed += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        return (
            opened,
            failed,
            if failed > 0 {
                Some("打开浏览器失败".to_string())
            } else {
                None
            },
        );
    }
    if browser.kind == "safari" {
        let mut opened = 0;
        let mut failed = 0;
        for url in urls {
            if spawn_detached("open", &["-a".into(), "Safari".into(), url.clone()]) {
                opened += 1;
            } else {
                failed += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        return (
            opened,
            failed,
            if failed > 0 {
                Some("打开浏览器失败".to_string())
            } else {
                None
            },
        );
    }
    if !Path::new(&browser.executable).exists() {
        return (
            0,
            urls.len() as i64,
            Some("未找到浏览器可执行文件，请重新扫描后再试".to_string()),
        );
    }
    let mut args = Vec::new();
    if browser.kind == "firefox" {
        if !profile_id.is_empty() {
            args.push("--new-instance".to_string());
            args.push("--profile".to_string());
            args.push(profile_id.to_string());
        }
        args.extend(urls.iter().cloned());
    } else {
        args.extend(urls.iter().cloned());
        if !profile_id.is_empty() {
            args.push(format!("--profile-directory={profile_id}"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut command_args = vec![
            "-na".to_string(),
            browser.executable.clone(),
            "--args".to_string(),
        ];
        command_args.extend(args);
        if spawn_detached("open", &command_args) {
            (urls.len() as i64, 0, None)
        } else {
            (0, urls.len() as i64, Some("打开浏览器失败".to_string()))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if spawn_detached(&browser.executable, &args) {
            (urls.len() as i64, 0, None)
        } else {
            (0, urls.len() as i64, Some("打开浏览器失败".to_string()))
        }
    }
}

fn open_sites(sites: &[QuickSite], browsers: &[DetectedBrowser]) -> Value {
    if sites.is_empty() {
        return json!({ "ok": false, "opened": 0, "fallback": 0, "failed": 0, "errors": ["没有可用的打开方式"] });
    }
    let system_browser = browsers
        .iter()
        .find(|browser| browser.id == SYSTEM_BROWSER_ID)
        .cloned()
        .unwrap_or(DetectedBrowser {
            id: SYSTEM_BROWSER_ID.to_string(),
            name: "系统默认浏览器".to_string(),
            kind: "system".to_string(),
            executable: String::new(),
            profiles: Vec::new(),
        });
    let mut batches: std::collections::HashMap<String, (DetectedBrowser, String, Vec<String>)> =
        std::collections::HashMap::new();
    let mut fallback = 0i64;
    for site in sites {
        for target in &site.targets {
            if target.browser_id == SYSTEM_BROWSER_ID {
                batches
                    .entry(SYSTEM_BROWSER_ID.to_string())
                    .or_insert_with(|| (system_browser.clone(), String::new(), Vec::new()))
                    .2
                    .push(site.url.clone());
                continue;
            }
            let found = browsers
                .iter()
                .find(|browser| browser.id == target.browser_id)
                .filter(|browser| Path::new(&browser.executable).exists());
            if let Some(browser) = found {
                let key = format!("{}:{}", target.browser_id, target.profile_id);
                batches
                    .entry(key)
                    .or_insert_with(|| (browser.clone(), target.profile_id.clone(), Vec::new()))
                    .2
                    .push(site.url.clone());
            } else {
                fallback += 1;
                batches
                    .entry(SYSTEM_BROWSER_ID.to_string())
                    .or_insert_with(|| (system_browser.clone(), String::new(), Vec::new()))
                    .2
                    .push(site.url.clone());
            }
        }
    }
    let mut opened = 0i64;
    let mut failed = 0i64;
    let mut errors: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for (_, (browser, profile, urls)) in batches {
        if !names.contains(&browser.name) {
            names.push(browser.name.clone());
        }
        let (ok_count, fail_count, error) = launch_batch(&browser, &profile, &urls);
        opened += ok_count;
        failed += fail_count;
        if let Some(error) = error {
            if !errors.contains(&error) {
                errors.push(error);
            }
        }
    }
    json!({
        "ok": opened > 0,
        "opened": opened,
        "fallback": fallback,
        "failed": failed,
        "browserNames": names,
        "errors": if errors.is_empty() { Value::Null } else { json!(errors) }
    })
}

fn validate_site_targets(targets: &[QuickSiteTarget]) -> Vec<QuickSiteTarget> {
    let value = serde_json::to_value(targets).unwrap_or(Value::Null);
    normalize_targets(Some(&value))
}

// ---------------- 命令 ----------------

fn emit(app: &AppHandle, service: &QuickSiteStore, groups: &QuickSiteGroupStore) {
    let _ = app.emit("quick-sites:changed", service.get_all());
    let _ = app.emit("quick-site-groups:changed", groups.get_all());
}

#[tauri::command]
pub fn quick_sites_list(state: State<'_, AppState>) -> Vec<QuickSite> {
    state.sites.get_all()
}

#[tauri::command]
pub fn quick_sites_create(
    app: AppHandle,
    state: State<'_, AppState>,
    draft: QuickSiteDraft,
) -> Value {
    let draft = QuickSiteDraft {
        targets: validate_site_targets(&draft.targets),
        ..draft
    };
    let result = state.sites.create(&draft);
    emit(&app, &state.sites, &state.site_groups);
    result
}

#[tauri::command]
pub fn quick_sites_update(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    draft: QuickSiteDraft,
) -> Value {
    let draft = QuickSiteDraft {
        targets: validate_site_targets(&draft.targets),
        ..draft
    };
    let result = state.sites.update(&id, &draft);
    emit(&app, &state.sites, &state.site_groups);
    result
}

#[tauri::command]
pub fn quick_sites_delete(app: AppHandle, state: State<'_, AppState>, id: String) {
    state.sites.remove(&id);
    emit(&app, &state.sites, &state.site_groups);
}

#[tauri::command]
pub fn quick_sites_open(state: State<'_, AppState>, id: String) -> Value {
    let Some(site) = state.sites.get_by_id(&id) else {
        return json!({ "ok": false, "opened": 0, "fallback": 0, "failed": 1, "browserNames": [], "errors": ["站点不存在"] });
    };
    let browsers = detect_browsers();
    open_sites(&[site], &browsers)
}

#[tauri::command]
pub fn quick_sites_list_browsers() -> BrowserScanResult {
    BrowserScanResult {
        browsers: detect_browsers(),
    }
}

#[tauri::command]
pub fn quick_site_groups_list(state: State<'_, AppState>) -> Vec<QuickSiteGroup> {
    state.site_groups.get_all()
}

#[tauri::command]
pub fn quick_site_groups_create(
    app: AppHandle,
    state: State<'_, AppState>,
    draft: QuickSiteGroupDraft,
) -> Value {
    let result = state.site_groups.create(&draft);
    emit(&app, &state.sites, &state.site_groups);
    result
}

#[tauri::command]
pub fn quick_site_groups_update(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    draft: QuickSiteGroupDraft,
) -> Value {
    let result = state.site_groups.update(&id, &draft);
    emit(&app, &state.sites, &state.site_groups);
    result
}

#[tauri::command]
pub fn quick_site_groups_delete(app: AppHandle, state: State<'_, AppState>, id: String) {
    state.site_groups.remove(&id);
    emit(&app, &state.sites, &state.site_groups);
}

#[tauri::command]
pub fn quick_site_groups_open(state: State<'_, AppState>, id: String) -> Value {
    let Some(group) = state.site_groups.get_by_id(&id) else {
        return json!({ "ok": false, "opened": 0, "fallback": 0, "failed": 0, "errors": ["编组不存在"] });
    };
    let mut sites = Vec::new();
    for site_id in &group.site_ids {
        if let Some(site) = state.sites.get_by_id(site_id) {
            sites.push(site);
        }
    }
    if sites.is_empty() {
        return json!({ "ok": false, "opened": 0, "fallback": 0, "failed": 0, "errors": ["编组内没有可打开的网站"] });
    }
    let browsers = detect_browsers();
    let result = open_sites(&sites, &browsers);
    json!({
        "ok": result.get("ok").cloned().unwrap_or(json!(false)),
        "opened": result.get("opened").cloned().unwrap_or(json!(0)),
        "fallback": result.get("fallback").cloned().unwrap_or(json!(0)),
        "failed": result.get("failed").cloned().unwrap_or(json!(0)),
        "errors": result.get("errors").cloned().unwrap_or(Value::Null)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_normalization() {
        assert_eq!(normalize_site_url("example.com"), "https://example.com/");
        assert_eq!(
            normalize_site_url("//example.com/a"),
            "https://example.com/a"
        );
        assert_eq!(
            normalize_site_url("http://example.com"),
            "http://example.com/"
        );
        assert_eq!(normalize_site_url("javascript:alert(1)"), "");
        assert_eq!(normalize_site_url("file:///etc/passwd"), "");
        assert_eq!(
            normalize_site_url("example.com:8080/a"),
            "https://example.com:8080/a"
        );
        assert_eq!(normalize_site_url(""), "");
    }

    #[test]
    fn name_falls_back_to_host() {
        assert_eq!(
            normalize_site_name("", "https://www.example.com/a"),
            "example.com"
        );
        assert_eq!(
            normalize_site_name("  我的站点  ", "https://example.com"),
            "我的站点"
        );
        assert_eq!(
            normalize_site_name("12345678901234567890123", "https://a.com")
                .chars()
                .count(),
            20
        );
    }

    #[test]
    fn targets_are_deduplicated_and_system_normalized() {
        let value = json!([
            { "browserId": "chrome", "profileId": " Default " },
            { "browserId": "chrome", "profileId": "Default" },
            { "browserId": "unknown", "profileId": "x" }
        ]);
        let targets = normalize_targets(Some(&value));
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].browser_id, "chrome");
        assert_eq!(targets[0].profile_id, "Default");
        assert_eq!(targets[1].browser_id, "system");
        assert_eq!(targets[1].profile_id, "");
    }
}
