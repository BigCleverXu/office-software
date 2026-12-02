use crate::db::Db;
use crate::models::*;
use crate::state::AppState;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

pub const HOLIDAY_CACHE_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

fn countdown_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Countdown> {
    Ok(Countdown {
        id: row.get("id")?,
        title: row.get("title")?,
        date: row.get("date")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub fn normalize_countdown_draft(draft: &CountdownDraft) -> Result<(String, String), String> {
    let title = draft.title.trim();
    if title.is_empty() {
        return Err("标题不能为空".to_string());
    }
    if title.chars().count() > 50 {
        return Err("标题不能超过 50 个字符".to_string());
    }
    if !is_date_only(&draft.date) {
        return Err("日期格式不合法".to_string());
    }
    Ok((title.to_string(), draft.date.clone()))
}

#[derive(Clone)]
pub struct CountdownStore {
    pub db: Arc<Db>,
}

impl CountdownStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    fn get_by_id(&self, id: &str) -> Option<Countdown> {
        self.db
            .conn()
            .query_row("SELECT * FROM countdowns WHERE id = ?", [id], |row| {
                countdown_from_row(row)
            })
            .ok()
    }

    pub fn get_all(&self) -> Vec<Countdown> {
        let conn = self.db.conn();
        let Ok(mut statement) =
            conn.prepare("SELECT * FROM countdowns ORDER BY date ASC, created_at ASC")
        else {
            return Vec::new();
        };
        let result = match statement.query_map([], countdown_from_row) {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    pub fn create(&self, draft: &CountdownDraft) -> Result<Countdown, String> {
        let (title, date) = normalize_countdown_draft(draft)?;
        let now = now_ms();
        let item = Countdown {
            id: uuid::Uuid::new_v4().to_string(),
            title,
            date,
            created_at: now,
            updated_at: now,
        };
        self.db
            .conn()
            .execute(
                "INSERT INTO countdowns (id, title, date, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
                rusqlite::params![item.id, item.title, item.date, item.created_at, item.updated_at],
            )
            .map_err(|error| error.to_string())?;
        Ok(item)
    }

    pub fn update(&self, id: &str, draft: &CountdownDraft) -> Result<Option<Countdown>, String> {
        let Some(current) = self.get_by_id(id) else {
            return Ok(None);
        };
        let (title, date) = normalize_countdown_draft(draft)?;
        let updated = Countdown {
            title,
            date,
            updated_at: now_ms(),
            ..current
        };
        self.db
            .conn()
            .execute(
                "UPDATE countdowns SET title = ?, date = ?, updated_at = ? WHERE id = ?",
                rusqlite::params![updated.title, updated.date, updated.updated_at, id],
            )
            .map_err(|error| error.to_string())?;
        Ok(Some(updated))
    }

    pub fn remove(&self, id: &str) {
        let _ = self
            .db
            .conn()
            .execute("DELETE FROM countdowns WHERE id = ?", [id]);
    }
}

// ---------------- 节假日 ----------------

fn builtin_holidays(year: i64) -> Vec<HolidayEntry> {
    if year != 2026 {
        return Vec::new();
    }
    let rows: [(&str, &str, &str); 39] = [
        ("2026-01-01", "元旦", "holiday"),
        ("2026-01-02", "元旦", "holiday"),
        ("2026-01-03", "元旦", "holiday"),
        ("2026-01-04", "元旦后补班", "workday"),
        ("2026-02-14", "春节前补班", "workday"),
        ("2026-02-15", "春节", "holiday"),
        ("2026-02-16", "除夕", "holiday"),
        ("2026-02-17", "初一", "holiday"),
        ("2026-02-18", "初二", "holiday"),
        ("2026-02-19", "初三", "holiday"),
        ("2026-02-20", "初四", "holiday"),
        ("2026-02-21", "初五", "holiday"),
        ("2026-02-22", "初六", "holiday"),
        ("2026-02-23", "初七", "holiday"),
        ("2026-02-28", "春节后补班", "workday"),
        ("2026-04-04", "清明节", "holiday"),
        ("2026-04-05", "清明节", "holiday"),
        ("2026-04-06", "清明节", "holiday"),
        ("2026-05-01", "劳动节", "holiday"),
        ("2026-05-02", "劳动节", "holiday"),
        ("2026-05-03", "劳动节", "holiday"),
        ("2026-05-04", "劳动节", "holiday"),
        ("2026-05-05", "劳动节", "holiday"),
        ("2026-05-09", "劳动节后补班", "workday"),
        ("2026-06-19", "端午节", "holiday"),
        ("2026-06-20", "端午节", "holiday"),
        ("2026-06-21", "端午节", "holiday"),
        ("2026-09-20", "中秋节前补班", "workday"),
        ("2026-09-25", "中秋节", "holiday"),
        ("2026-09-26", "中秋节", "holiday"),
        ("2026-09-27", "中秋节", "holiday"),
        ("2026-10-01", "国庆节", "holiday"),
        ("2026-10-02", "国庆节", "holiday"),
        ("2026-10-03", "国庆节", "holiday"),
        ("2026-10-04", "国庆节", "holiday"),
        ("2026-10-05", "国庆节", "holiday"),
        ("2026-10-06", "国庆节", "holiday"),
        ("2026-10-07", "国庆节", "holiday"),
        ("2026-10-10", "国庆节后补班", "workday"),
    ];
    rows.iter()
        .map(|(date, name, kind)| HolidayEntry {
            date: date.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
        })
        .collect()
}

fn valid_year(year: i64) -> bool {
    (1900..=2100).contains(&year)
}

#[derive(Clone)]
pub struct HolidayService {
    pub db: Arc<Db>,
}

impl HolidayService {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    fn read_cache(&self, year: i64) -> Option<(Vec<HolidayEntry>, i64)> {
        let conn = self.db.conn();
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT payload, fetched_at FROM holiday_cache WHERE year = ?",
                [year],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        let (payload, fetched_at) = row?;
        let entries: Vec<HolidayEntry> = serde_json::from_str(&payload).ok()?;
        Some((entries, fetched_at))
    }

    pub fn get_year(&self, year: i64, app: &AppHandle) -> HolidayYear {
        if !valid_year(year) {
            return HolidayYear {
                year,
                entries: Vec::new(),
                source: "none".to_string(),
            };
        }
        if let Some((entries, fetched_at)) = self.read_cache(year) {
            if now_ms() - fetched_at > HOLIDAY_CACHE_TTL_MS {
                let service = self.clone();
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    service.refresh(year, handle).await;
                });
            }
            return HolidayYear {
                year,
                entries,
                source: "cache".to_string(),
            };
        }
        let builtin = builtin_holidays(year);
        let service = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            service.refresh(year, handle).await;
        });
        HolidayYear {
            year,
            entries: builtin.clone(),
            source: if builtin.is_empty() {
                "none".to_string()
            } else {
                "builtin".to_string()
            },
        }
    }

    pub async fn refresh(&self, year: i64, app: AppHandle) {
        if !valid_year(year) {
            return;
        }
        if let Some((_, fetched_at)) = self.read_cache(year) {
            if now_ms() - fetched_at <= HOLIDAY_CACHE_TTL_MS {
                return;
            }
        }
        let client = reqwest::Client::new();
        let url = format!("https://timor.tech/api/holiday/year/{year}");
        let result = client
            .get(url)
            .header("User-Agent", "reminder-app")
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await;
        let Ok(response) = result else {
            return;
        };
        if !response.status().is_success() {
            return;
        }
        let Ok(payload) = response.json::<serde_json::Value>().await else {
            return;
        };
        if payload.get("code").and_then(|value| value.as_i64()) != Some(0) {
            return;
        }
        let Some(holiday) = payload.get("holiday").and_then(|value| value.as_object()) else {
            return;
        };
        let mut by_date = std::collections::BTreeMap::new();
        for value in holiday.values() {
            let Some(record) = value.as_object() else {
                continue;
            };
            let date = record
                .get("date")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let name = record
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let flag = record.get("holiday").and_then(|value| value.as_bool());
            if !is_date_only(date) || name.is_empty() || flag.is_none() {
                continue;
            }
            by_date.insert(
                date.to_string(),
                HolidayEntry {
                    date: date.to_string(),
                    name: name.to_string(),
                    kind: if flag == Some(true) {
                        "holiday".to_string()
                    } else {
                        "workday".to_string()
                    },
                },
            );
        }
        let entries: Vec<HolidayEntry> = by_date.into_values().collect();
        if let Ok(text) = serde_json::to_string(&entries) {
            let _ = self.db.conn().execute(
                "INSERT OR REPLACE INTO holiday_cache (year, payload, fetched_at) VALUES (?, ?, ?)",
                rusqlite::params![year, text, now_ms()],
            );
        }
        let _ = app.emit(
            "calendar:holidays:changed",
            HolidayYear {
                year,
                entries,
                source: "remote".to_string(),
            },
        );
    }
}

// ---------------- 日程事件 ----------------

#[derive(Clone)]
pub struct CalendarEventStore {
    pub db: Arc<Db>,
}

fn event_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CalendarEvent> {
    Ok(CalendarEvent {
        id: row.get("id")?,
        title: row.get("title")?,
        date: row.get("date")?,
        start_at: row.get("start_at")?,
        amount_ml: row.get("amount_ml")?,
        source: row.get("source")?,
        source_id: row.get("source_id")?,
        created_at: row.get("created_at")?,
    })
}

impl CalendarEventStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn list_by_range(&self, from: &str, to: &str) -> Vec<CalendarEvent> {
        if !is_date_only(from) || !is_date_only(to) || from > to {
            return Vec::new();
        }
        let conn = self.db.conn();
        let Ok(mut statement) = conn.prepare(
            "SELECT * FROM calendar_events WHERE date >= ? AND date <= ? ORDER BY date ASC, start_at ASC",
        ) else {
            return Vec::new();
        };
        let result = match statement.query_map(rusqlite::params![from, to], event_from_row) {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    pub fn upsert_water_records(&self, records: &[WaterRecord]) -> i64 {
        if records.is_empty() {
            return 0;
        }
        let conn = self.db.conn();
        let Ok(mut statement) = conn.prepare(
            r#"INSERT OR IGNORE INTO calendar_events (
                id, title, date, start_at, amount_ml, source, source_id, created_at
            ) VALUES (?, ?, ?, ?, ?, 'water', ?, ?)"#,
        ) else {
            return 0;
        };
        let created_at = now_ms();
        let mut created = 0i64;
        let _ = conn.execute_batch("BEGIN");
        for record in records {
            let date = local_date_of(record.drank_at);
            if date.is_empty() {
                continue;
            }
            if let Ok(changes) = statement.execute(rusqlite::params![
                uuid::Uuid::new_v4().to_string(),
                format!("喝水 {} ml", record.amount_ml),
                date,
                record.drank_at,
                record.amount_ml,
                record.id,
                created_at
            ]) {
                created += changes as i64;
            }
        }
        let _ = conn.execute_batch("COMMIT");
        created
    }

    pub fn remove_by_source_ids(&self, ids: &[String]) -> i64 {
        if ids.is_empty() {
            return 0;
        }
        let conn = self.db.conn();
        let Ok(mut statement) = conn.prepare("DELETE FROM calendar_events WHERE source_id = ?")
        else {
            return 0;
        };
        let mut removed = 0i64;
        for id in ids {
            if let Ok(changes) = statement.execute([id]) {
                removed += changes as i64;
            }
        }
        removed
    }
}

fn broadcast_countdowns(app: &AppHandle, store: &CountdownStore) {
    let _ = app.emit("calendar:countdowns:changed", store.get_all());
}

#[tauri::command]
pub fn calendar_list_countdowns(state: State<'_, AppState>) -> Vec<Countdown> {
    state.countdowns.get_all()
}

#[tauri::command]
pub fn calendar_create_countdown(
    app: AppHandle,
    state: State<'_, AppState>,
    draft: CountdownDraft,
) -> Result<Countdown, String> {
    let item = state.countdowns.create(&draft)?;
    broadcast_countdowns(&app, &state.countdowns);
    Ok(item)
}

#[tauri::command]
pub fn calendar_update_countdown(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    draft: CountdownDraft,
) -> Result<Option<Countdown>, String> {
    let item = state.countdowns.update(&id, &draft)?;
    broadcast_countdowns(&app, &state.countdowns);
    Ok(item)
}

#[tauri::command]
pub fn calendar_remove_countdown(app: AppHandle, state: State<'_, AppState>, id: String) {
    state.countdowns.remove(&id);
    broadcast_countdowns(&app, &state.countdowns);
}

#[tauri::command]
pub fn calendar_get_holidays(app: AppHandle, state: State<'_, AppState>, year: i64) -> HolidayYear {
    state.holidays.get_year(year, &app)
}

#[tauri::command]
pub fn calendar_list_events(
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> Vec<CalendarEvent> {
    state.events.list_by_range(&from, &to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_validation() {
        let ok = normalize_countdown_draft(&CountdownDraft {
            title: "  项目上线  ".into(),
            date: "2026-03-01".into(),
        })
        .unwrap();
        assert_eq!(ok.0, "项目上线");
        assert!(normalize_countdown_draft(&CountdownDraft {
            title: "".into(),
            date: "2026-03-01".into()
        })
        .is_err());
        assert!(normalize_countdown_draft(&CountdownDraft {
            title: "a".repeat(51),
            date: "2026-03-01".into()
        })
        .is_err());
        assert!(normalize_countdown_draft(&CountdownDraft {
            title: "标题".into(),
            date: "2026-02-29".into()
        })
        .is_err());
    }

    #[test]
    fn builtin_holidays_cover_2026() {
        let entries = builtin_holidays(2026);
        assert_eq!(entries.len(), 39);
        assert!(entries
            .iter()
            .any(|entry| entry.date == "2026-02-17" && entry.kind == "holiday"));
        assert!(entries
            .iter()
            .any(|entry| entry.date == "2026-02-28" && entry.kind == "workday"));
        assert!(builtin_holidays(2025).is_empty());
    }
}
