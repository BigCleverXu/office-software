use crate::db::Db;
use crate::models::*;
use crate::modules::calendar::CalendarEventStore;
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

/// 将饮水记录写入日历并标记已同步，返回新建事件数量
fn sync_records(
    water: &WaterStore,
    events: &CalendarEventStore,
    records: &[WaterRecord],
    now: i64,
) -> i64 {
    if records.is_empty() {
        return 0;
    }
    let created = events.upsert_water_records(records);
    let ids: Vec<String> = records.iter().map(|record| record.id.clone()).collect();
    water.mark_synced(&ids, now);
    created
}

/// 补齐今日尚未同步的历史记录，返回新建事件数量
fn backfill_today(water: &WaterStore, events: &CalendarEventStore, now: i64) -> i64 {
    let (from, to) = local_day_range(now);
    let pending: Vec<WaterRecord> = water
        .list_records(from, to)
        .into_iter()
        .filter(|record| record.synced_at.is_none())
        .collect();
    sync_records(water, events, &pending, now)
}

#[tauri::command]
pub fn water_get_state(app: AppHandle, state: State<'_, AppState>) -> WaterState {
    let now = now_ms();
    if backfill_today(&state.water, &state.events, now) > 0 {
        let _ = app.emit("calendar:events:changed", ());
    }
    build_state(&state.water, now)
}

#[tauri::command]
pub fn water_add_cup(app: AppHandle, state: State<'_, AppState>) -> WaterState {
    let now = now_ms();
    let cup_ml = state.water.get_settings().cup_ml;
    if let Some(record) = state.water.add_cup(cup_ml, now) {
        sync_records(&state.water, &state.events, &[record], now);
        let _ = app.emit("calendar:events:changed", ());
    }
    build_state(&state.water, now)
}

#[tauri::command]
pub fn water_set_cup(state: State<'_, AppState>, cup_ml: i64) -> Option<WaterState> {
    state.water.set_cup_ml(cup_ml)?;
    Some(build_state(&state.water, now_ms()))
}

#[tauri::command]
pub fn water_remove_last(app: AppHandle, state: State<'_, AppState>) -> WaterState {
    let now = now_ms();
    if let Some(removed) = state.water.remove_last(now) {
        state.events.remove_by_source_ids(&[removed.id]);
        let _ = app.emit("calendar:events:changed", ());
    }
    build_state(&state.water, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (WaterStore, CalendarEventStore) {
        let db = Arc::new(Db::open_in_memory().unwrap());
        (WaterStore::new(db.clone()), CalendarEventStore::new(db))
    }

    fn today_events(events: &CalendarEventStore, now: i64) -> Vec<CalendarEvent> {
        let date = local_date_of(now);
        events.list_by_range(&date, &date)
    }

    #[test]
    fn add_cup_syncs_event_and_marks_record() {
        let (water, events) = setup();
        let now = now_ms();
        let record = water.add_cup(500, now).unwrap();
        assert_eq!(
            sync_records(&water, &events, std::slice::from_ref(&record), now),
            1
        );

        let list = today_events(&events, now);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].source, "water");
        assert_eq!(list[0].source_id, record.id);
        assert_eq!(list[0].amount_ml, 500);

        let (from, to) = local_day_range(now);
        let records = water.list_records(from, to);
        assert_eq!(records.len(), 1);
        assert!(records[0].synced_at.is_some());

        // 重复同步不会产生重复事件
        assert_eq!(
            sync_records(&water, &events, std::slice::from_ref(&record), now),
            0
        );
        assert_eq!(today_events(&events, now).len(), 1);
    }

    #[test]
    fn backfill_syncs_unsynced_records_once() {
        let (water, events) = setup();
        let now = now_ms();
        water.add_cup(500, now).unwrap();
        water.add_cup(300, now).unwrap();
        assert!(today_events(&events, now).is_empty());

        assert_eq!(backfill_today(&water, &events, now), 2);
        assert_eq!(today_events(&events, now).len(), 2);

        let (from, to) = local_day_range(now);
        assert!(water
            .list_records(from, to)
            .iter()
            .all(|record| record.synced_at.is_some()));

        // 第二次调用不再新增
        assert_eq!(backfill_today(&water, &events, now), 0);
        assert_eq!(today_events(&events, now).len(), 2);
    }

    #[test]
    fn remove_last_deletes_calendar_event() {
        let (water, events) = setup();
        let now = now_ms();
        let record = water.add_cup(500, now).unwrap();
        sync_records(&water, &events, std::slice::from_ref(&record), now);
        assert_eq!(today_events(&events, now).len(), 1);

        let removed = water.remove_last(now).unwrap();
        assert_eq!(removed.id, record.id);
        events.remove_by_source_ids(&[removed.id]);

        assert!(today_events(&events, now).is_empty());
        let (from, to) = local_day_range(now);
        assert!(water.list_records(from, to).is_empty());
    }
}
