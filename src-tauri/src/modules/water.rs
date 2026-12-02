use crate::db::Db;
use crate::models::*;
use crate::state::AppState;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

fn record_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<WaterRecord>> {
    let amount: i64 = row.get("amount_ml")?;
    if amount <= 0 {
        return Ok(None);
    }
    Ok(Some(WaterRecord {
        id: row.get("id")?,
        amount_ml: amount,
        drank_at: row.get("drank_at")?,
        synced_at: row.get("synced_at")?,
    }))
}

#[derive(Clone)]
pub struct WaterStore {
    pub db: Arc<Db>,
}

impl WaterStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn get_settings(&self) -> WaterSettings {
        let conn = self.db.conn();
        let row: Option<(i64, i64)> = conn
            .query_row(
                "SELECT cup_ml, updated_at FROM water_settings WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        match row {
            Some((cup_ml, updated_at)) => WaterSettings {
                cup_ml: if is_valid_cup_ml(cup_ml) {
                    cup_ml
                } else {
                    DEFAULT_CUP_ML
                },
                updated_at: if updated_at > 0 {
                    Some(updated_at)
                } else {
                    None
                },
            },
            None => WaterSettings {
                cup_ml: DEFAULT_CUP_ML,
                updated_at: None,
            },
        }
    }

    pub fn set_cup_ml(&self, cup_ml: i64) -> Option<WaterSettings> {
        if !is_valid_cup_ml(cup_ml) {
            return None;
        }
        let updated_at = now_ms();
        let _ = self.db.conn().execute(
            "INSERT OR REPLACE INTO water_settings (id, cup_ml, updated_at) VALUES (1, ?, ?)",
            rusqlite::params![cup_ml, updated_at],
        );
        Some(WaterSettings {
            cup_ml,
            updated_at: Some(updated_at),
        })
    }

    pub fn list_records(&self, from: i64, to: i64) -> Vec<WaterRecord> {
        let conn = self.db.conn();
        let Ok(mut statement) = conn.prepare(
            r#"SELECT id, amount_ml, drank_at, synced_at FROM water_records
               WHERE drank_at >= ? AND drank_at < ?
               ORDER BY drank_at DESC, created_at DESC"#,
        ) else {
            return Vec::new();
        };
        let result = match statement.query_map(rusqlite::params![from, to], record_from_row) {
            Ok(iter) => iter.filter_map(|row| row.ok()).flatten().collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    pub fn add_cup(&self, amount_ml: i64, at: i64) -> Option<WaterRecord> {
        if !is_valid_cup_ml(amount_ml) {
            return None;
        }
        let record = WaterRecord {
            id: uuid::Uuid::new_v4().to_string(),
            amount_ml,
            drank_at: at,
            synced_at: None,
        };
        let _ = self.db.conn().execute(
            "INSERT INTO water_records (id, amount_ml, drank_at, synced_at, created_at) VALUES (?, ?, ?, NULL, ?)",
            rusqlite::params![record.id, record.amount_ml, record.drank_at, at],
        );
        Some(record)
    }

    pub fn remove_last(&self, at: i64) -> Option<WaterRecord> {
        let (from, to) = local_day_range(at);
        let conn = self.db.conn();
        let row: Option<WaterRecord> = conn
            .query_row(
                r#"SELECT id, amount_ml, drank_at, synced_at FROM water_records
                   WHERE drank_at >= ? AND drank_at < ?
                   ORDER BY drank_at DESC, created_at DESC LIMIT 1"#,
                rusqlite::params![from, to],
                |row| {
                    Ok(WaterRecord {
                        id: row.get(0)?,
                        amount_ml: row.get(1)?,
                        drank_at: row.get(2)?,
                        synced_at: row.get(3)?,
                    })
                },
            )
            .ok();
        if let Some(record) = &row {
            let _ = conn.execute("DELETE FROM water_records WHERE id = ?", [&record.id]);
        }
        row
    }

    pub fn mark_synced(&self, ids: &[String], at: i64) -> i64 {
        if ids.is_empty() {
            return 0;
        }
        let conn = self.db.conn();
        let Ok(mut statement) = conn
            .prepare("UPDATE water_records SET synced_at = ? WHERE id = ? AND synced_at IS NULL")
        else {
            return 0;
        };
        let mut count = 0i64;
        for id in ids {
            if let Ok(changes) = statement.execute(rusqlite::params![at, id]) {
                count += changes as i64;
            }
        }
        count
    }
}

fn build_state(store: &WaterStore, at: i64) -> WaterState {
    let (from, to) = local_day_range(at);
    let records = store.list_records(from, to);
    let today_count = records.len() as i64;
    let today_total_ml: i64 = records.iter().map(|record| record.amount_ml.max(0)).sum();
    WaterState {
        settings: store.get_settings(),
        records,
        today_count,
        today_total_ml,
    }
}

#[tauri::command]
pub fn water_get_state(state: State<'_, AppState>) -> WaterState {
    build_state(&state.water, now_ms())
}

#[tauri::command]
pub fn water_add_cup(state: State<'_, AppState>) -> WaterState {
    let cup_ml = state.water.get_settings().cup_ml;
    state.water.add_cup(cup_ml, now_ms());
    build_state(&state.water, now_ms())
}

#[tauri::command]
pub fn water_set_cup(state: State<'_, AppState>, cup_ml: i64) -> Option<WaterState> {
    state.water.set_cup_ml(cup_ml)?;
    Some(build_state(&state.water, now_ms()))
}

#[tauri::command]
pub fn water_remove_last(app: AppHandle, state: State<'_, AppState>) -> WaterState {
    if let Some(removed) = state.water.remove_last(now_ms()) {
        state.events.remove_by_source_ids(&[removed.id]);
        let _ = app.emit("calendar:events:changed", ());
    }
    build_state(&state.water, now_ms())
}

#[tauri::command]
pub fn water_sync_calendar(app: AppHandle, state: State<'_, AppState>) -> WaterSyncResult {
    let now = now_ms();
    let (from, to) = local_day_range(now);
    let records = state.water.list_records(from, to);
    if records.is_empty() {
        return WaterSyncResult {
            ok: true,
            event_count: 0,
            message: "今日没有可同步的记录".to_string(),
        };
    }
    let created = state.events.upsert_water_records(&records);
    let ids: Vec<String> = records.iter().map(|record| record.id.clone()).collect();
    state.water.mark_synced(&ids, now);
    let _ = app.emit("calendar:events:changed", ());
    WaterSyncResult {
        ok: true,
        event_count: created,
        message: if created > 0 {
            format!("已同步 {created} 条记录到应用日历")
        } else {
            "今日记录已同步到应用日历".to_string()
        },
    }
}
