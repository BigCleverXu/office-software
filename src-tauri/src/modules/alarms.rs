use crate::db::Db;
use crate::models::*;
use crate::state::AppState;
use chrono::TimeZone;
use tauri::{AppHandle, Emitter, State};

#[derive(Clone)]
pub struct AlarmStore {
    pub db: std::sync::Arc<Db>,
}

fn row_to_alarm(row: &rusqlite::Row<'_>) -> rusqlite::Result<Alarm> {
    let weekdays_text: String = row.get("weekdays")?;
    let weekdays: Vec<i64> = serde_json::from_str(&weekdays_text).unwrap_or_default();
    Ok(Alarm {
        id: row.get("id")?,
        label: row.get("label")?,
        time: row.get("time")?,
        repeat: row.get("repeat")?,
        weekdays,
        interval_value: row.get("interval_value")?,
        interval_unit: row.get("interval_unit")?,
        next_fire_at: row.get("next_fire_at")?,
        enabled: row.get::<_, i64>("enabled")? == 1,
        created_at: row.get("created_at")?,
        last_fired_at: row.get("last_fired_at")?,
    })
}

impl AlarmStore {
    pub fn new(db: std::sync::Arc<Db>) -> Self {
        Self { db }
    }

    fn get_by_id(&self, id: &str) -> Option<Alarm> {
        let conn = self.db.conn();
        conn.query_row("SELECT * FROM alarms WHERE id = ?", [id], |row| {
            row_to_alarm(row)
        })
        .ok()
    }

    pub fn get_all(&self) -> Vec<Alarm> {
        let conn = self.db.conn();
        let mut statement =
            match conn.prepare("SELECT * FROM alarms ORDER BY created_at ASC, rowid ASC") {
                Ok(statement) => statement,
                Err(_) => return Vec::new(),
            };
        let rows = statement.query_map([], row_to_alarm);
        match rows {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn create(&self, draft: &AlarmDraft) -> Alarm {
        let now = now_ms();
        let alarm = Alarm {
            id: uuid::Uuid::new_v4().to_string(),
            label: draft.label.clone(),
            time: draft.time.clone(),
            repeat: draft.repeat.clone(),
            weekdays: draft.weekdays.clone(),
            interval_value: draft.interval_value,
            interval_unit: draft.interval_unit.clone(),
            next_fire_at: if draft.repeat == "interval" {
                Some(now + interval_ms(draft.interval_value, &draft.interval_unit))
            } else {
                None
            },
            enabled: draft.enabled,
            created_at: now,
            last_fired_at: None,
        };
        let conn = self.db.conn();
        let _ = conn.execute(
            r#"INSERT INTO alarms (
                id, label, time, repeat, weekdays, interval_value,
                interval_unit, next_fire_at, enabled, created_at, last_fired_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            rusqlite::params![
                alarm.id,
                alarm.label,
                alarm.time,
                alarm.repeat,
                serde_json::to_string(&alarm.weekdays).unwrap_or_else(|_| "[]".into()),
                alarm.interval_value,
                alarm.interval_unit,
                alarm.next_fire_at,
                if alarm.enabled { 1 } else { 0 },
                alarm.created_at,
                alarm.last_fired_at
            ],
        );
        alarm
    }

    pub fn update(&self, id: &str, draft: &AlarmDraft) -> Option<Alarm> {
        let current = self.get_by_id(id)?;
        let updated = Alarm {
            label: draft.label.clone(),
            time: draft.time.clone(),
            repeat: draft.repeat.clone(),
            weekdays: draft.weekdays.clone(),
            interval_value: draft.interval_value,
            interval_unit: draft.interval_unit.clone(),
            next_fire_at: if draft.repeat == "interval" {
                Some(now_ms() + interval_ms(draft.interval_value, &draft.interval_unit))
            } else {
                None
            },
            enabled: draft.enabled,
            ..current
        };
        let conn = self.db.conn();
        let _ = conn.execute(
            r#"UPDATE alarms SET
                label = ?, time = ?, repeat = ?, weekdays = ?, interval_value = ?,
                interval_unit = ?, next_fire_at = ?, enabled = ?
              WHERE id = ?"#,
            rusqlite::params![
                updated.label,
                updated.time,
                updated.repeat,
                serde_json::to_string(&updated.weekdays).unwrap_or_else(|_| "[]".into()),
                updated.interval_value,
                updated.interval_unit,
                updated.next_fire_at,
                if updated.enabled { 1 } else { 0 },
                id
            ],
        );
        Some(updated)
    }

    pub fn remove(&self, id: &str) {
        let _ = self
            .db
            .conn()
            .execute("DELETE FROM alarms WHERE id = ?", [id]);
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Option<Alarm> {
        let current = self.get_by_id(id)?;
        let mut updated = Alarm {
            enabled,
            ..current.clone()
        };
        if enabled && current.repeat == "interval" {
            updated.next_fire_at =
                Some(now_ms() + interval_ms(current.interval_value, &current.interval_unit));
        }
        let conn = self.db.conn();
        let _ = conn.execute(
            "UPDATE alarms SET enabled = ?, next_fire_at = ? WHERE id = ?",
            rusqlite::params![
                if updated.enabled { 1 } else { 0 },
                updated.next_fire_at,
                id
            ],
        );
        Some(updated)
    }

    pub fn mark_fired(&self, id: &str, at: i64, next_fire_at: Option<i64>) -> Option<Alarm> {
        let current = self.get_by_id(id)?;
        let updated = Alarm {
            last_fired_at: Some(at),
            next_fire_at: next_fire_at.or(current.next_fire_at),
            ..current
        };
        let conn = self.db.conn();
        let _ = conn.execute(
            "UPDATE alarms SET last_fired_at = ?, next_fire_at = ? WHERE id = ?",
            rusqlite::params![updated.last_fired_at, updated.next_fire_at, id],
        );
        Some(updated)
    }
}

/// 重复规则是否命中某天（0=周日，与 JS Date.getDay 保持一致）
pub fn matches_repeat(alarm: &Alarm, weekday: i64) -> bool {
    match alarm.repeat.as_str() {
        "daily" | "interval" | "none" => true,
        "weekdays" => (1..=5).contains(&weekday),
        "weekly" => alarm.weekdays.contains(&weekday),
        _ => false,
    }
}

/// 判断提醒是否应在该时刻触发
pub fn should_fire(alarm: &Alarm, now: i64) -> bool {
    if !alarm.enabled {
        return false;
    }
    if alarm.repeat == "interval" {
        return alarm
            .next_fire_at
            .map(|value| now >= value)
            .unwrap_or(false);
    }
    let Some(date) = chrono::Local.timestamp_millis_opt(now).single() else {
        return false;
    };
    let weekday = weekday_index(date.date_naive());
    local_clock_of(now) == alarm.time && matches_repeat(alarm, weekday)
}

pub fn fire_key(alarm: &Alarm, now: i64) -> String {
    format!(
        "{}|{}|{}",
        alarm.id,
        local_date_of(now),
        local_clock_of(now)
    )
}

fn broadcast(app: &AppHandle, store: &AlarmStore) {
    let _ = app.emit("alarms:changed", store.get_all());
}

#[tauri::command]
pub fn alarms_list(state: State<'_, AppState>) -> Vec<Alarm> {
    state.alarms.get_all()
}

#[tauri::command]
pub fn alarms_create(app: AppHandle, state: State<'_, AppState>, draft: AlarmDraft) -> Alarm {
    let alarm = state.alarms.create(&draft);
    broadcast(&app, &state.alarms);
    alarm
}

#[tauri::command]
pub fn alarms_update(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    draft: AlarmDraft,
) -> Option<Alarm> {
    let alarm = state.alarms.update(&id, &draft);
    broadcast(&app, &state.alarms);
    alarm
}

#[tauri::command]
pub fn alarms_delete(app: AppHandle, state: State<'_, AppState>, id: String) {
    state.alarms.remove(&id);
    broadcast(&app, &state.alarms);
}

#[tauri::command]
pub fn alarms_toggle(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Option<Alarm> {
    let alarm = state.alarms.set_enabled(&id, enabled);
    broadcast(&app, &state.alarms);
    alarm
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn alarm(repeat: &str, enabled: bool) -> Alarm {
        Alarm {
            id: "a1".into(),
            label: "测试".into(),
            time: "09:30".into(),
            repeat: repeat.into(),
            weekdays: vec![1],
            interval_value: 30,
            interval_unit: "minutes".into(),
            next_fire_at: None,
            enabled,
            created_at: 0,
            last_fired_at: None,
        }
    }

    #[test]
    fn fires_on_matching_minute() {
        let at = chrono::Local
            .with_ymd_and_hms(2026, 3, 2, 9, 30, 5)
            .single()
            .unwrap()
            .timestamp_millis();
        assert!(should_fire(&alarm("daily", true), at));
        assert!(!should_fire(&alarm("daily", false), at));
        assert!(should_fire(&alarm("weekly", true), at));
        assert!(should_fire(&alarm("weekdays", true), at));
    }

    #[test]
    fn interval_uses_next_fire_at() {
        let mut item = alarm("interval", true);
        item.next_fire_at = Some(1000);
        assert!(should_fire(&item, 1000));
        assert!(!should_fire(&item, 999));
    }

    #[test]
    fn fire_key_is_unique_per_minute() {
        let at = chrono::Local
            .with_ymd_and_hms(2026, 3, 2, 9, 30, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        let key = fire_key(&alarm("daily", true), at);
        assert!(key.starts_with("a1|2026-03-02|09:30"));
    }
}
