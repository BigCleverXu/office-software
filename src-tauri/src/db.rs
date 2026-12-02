use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

use crate::models::{normalize_alarm_value, normalize_market_item, normalize_market_settings};
use parking_lot::{Mutex, MutexGuard};

pub const SCHEMA_VERSION: i64 = 13;

const NOTES_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS notes (
  id         TEXT PRIMARY KEY,
  title      TEXT NOT NULL DEFAULT '',
  content    TEXT NOT NULL DEFAULT '',
  color      TEXT NOT NULL DEFAULT 'default',
  category   TEXT NOT NULL DEFAULT '',
  pinned     INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
"#;

const COUNTDOWNS_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS countdowns (
  id         TEXT PRIMARY KEY,
  title      TEXT NOT NULL DEFAULT '',
  date       TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_countdowns_date ON countdowns(date);
"#;

const HOLIDAY_CACHE_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS holiday_cache (
  year       INTEGER PRIMARY KEY,
  payload    TEXT NOT NULL,
  fetched_at INTEGER NOT NULL
);
"#;

const FILE_INDEX_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS file_index (
  path        TEXT PRIMARY KEY,
  root        TEXT NOT NULL,
  name        TEXT NOT NULL,
  name_lower  TEXT NOT NULL,
  dir         TEXT NOT NULL,
  extension   TEXT NOT NULL DEFAULT '',
  kind        TEXT NOT NULL,
  size        INTEGER NOT NULL DEFAULT 0,
  modified_at INTEGER NOT NULL DEFAULT 0,
  run_token   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_file_index_name ON file_index(name_lower);
CREATE INDEX IF NOT EXISTS idx_file_index_kind ON file_index(kind);
CREATE INDEX IF NOT EXISTS idx_file_index_root ON file_index(root);
"#;

const QUICK_SITES_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS quick_sites (
  id         TEXT PRIMARY KEY,
  name       TEXT NOT NULL DEFAULT '',
  url        TEXT NOT NULL,
  browser_id TEXT NOT NULL DEFAULT 'system',
  profile_id TEXT NOT NULL DEFAULT '',
  targets    TEXT NOT NULL DEFAULT '',
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_quick_sites_sort ON quick_sites(sort_order);
"#;

const QUICK_SITE_GROUPS_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS quick_site_groups (
  id         TEXT PRIMARY KEY,
  name       TEXT NOT NULL DEFAULT '',
  site_ids   TEXT NOT NULL DEFAULT '[]',
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_quick_site_groups_sort ON quick_site_groups(sort_order);
"#;

const WATCHLIST_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS watchlist (
  symbol     TEXT PRIMARY KEY,
  code       TEXT NOT NULL,
  market     TEXT NOT NULL,
  name       TEXT NOT NULL DEFAULT '',
  added_at   INTEGER NOT NULL,
  sort_order INTEGER NOT NULL DEFAULT 0,
  shares     REAL NOT NULL DEFAULT 0,
  cost       REAL NOT NULL DEFAULT 0
);
"#;

const GOLD_HOLDING_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS gold_holding (
  id         INTEGER PRIMARY KEY CHECK (id = 1),
  grams      REAL NOT NULL DEFAULT 0,
  cost       REAL NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0
);
"#;

const WATER_TABLES_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS water_settings (
  id         INTEGER PRIMARY KEY CHECK (id = 1),
  cup_ml     INTEGER NOT NULL DEFAULT 500,
  updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS water_records (
  id         TEXT PRIMARY KEY,
  amount_ml  INTEGER NOT NULL,
  drank_at   INTEGER NOT NULL,
  synced_at  INTEGER,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_water_records_drank_at ON water_records(drank_at);
"#;

const CALENDAR_EVENTS_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS calendar_events (
  id         TEXT PRIMARY KEY,
  title      TEXT NOT NULL DEFAULT '',
  date       TEXT NOT NULL,
  start_at   INTEGER NOT NULL,
  amount_ml  INTEGER NOT NULL DEFAULT 0,
  source     TEXT NOT NULL DEFAULT 'water',
  source_id  TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_calendar_events_date ON calendar_events(date);
"#;

const MARKET_ALERTS_TABLE_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS market_alerts (
  id                TEXT PRIMARY KEY,
  symbol            TEXT NOT NULL,
  name              TEXT NOT NULL DEFAULT '',
  kind              TEXT NOT NULL DEFAULT 'above',
  threshold         REAL,
  range_low         REAL,
  range_high        REAL,
  enabled           INTEGER NOT NULL DEFAULT 1,
  created_at        INTEGER NOT NULL,
  last_triggered_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_market_alerts_symbol ON market_alerts(symbol);
"#;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS alarms (
  id             TEXT PRIMARY KEY,
  label          TEXT NOT NULL DEFAULT '',
  time           TEXT NOT NULL DEFAULT '',
  repeat         TEXT NOT NULL DEFAULT 'none',
  weekdays       TEXT NOT NULL DEFAULT '[]',
  interval_value INTEGER NOT NULL DEFAULT 0,
  interval_unit  TEXT NOT NULL DEFAULT 'minutes',
  next_fire_at   INTEGER,
  enabled        INTEGER NOT NULL DEFAULT 1,
  created_at     INTEGER NOT NULL,
  last_fired_at  INTEGER
);
CREATE TABLE IF NOT EXISTS watchlist (
  symbol     TEXT PRIMARY KEY,
  code       TEXT NOT NULL,
  market     TEXT NOT NULL,
  name       TEXT NOT NULL DEFAULT '',
  added_at   INTEGER NOT NULL,
  sort_order INTEGER NOT NULL DEFAULT 0,
  shares     REAL NOT NULL DEFAULT 0,
  cost       REAL NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS settings (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
"#;

/// SQLite 连接封装：短事务加锁，避免跨 await 持有。
pub struct Db {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self {
            conn: Mutex::new(conn),
            path: Some(path.to_path_buf()),
        };
        db.apply_schema()?;
        let legacy_dir = path.parent().map(|p| p.to_path_buf());
        if let Some(dir) = legacy_dir {
            if let Err(error) = db.migrate_legacy(&dir) {
                eprintln!("迁移旧数据失败: {error}");
            }
        }
        Ok(db)
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self {
            conn: Mutex::new(conn),
            path: None,
        };
        db.apply_schema()?;
        Ok(db)
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock()
    }

    /// 当前数据库文件路径；内存数据库返回 None。
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn user_version(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap_or(0)
    }

    fn table_columns(conn: &Connection, table: &str) -> Vec<String> {
        let mut statement = match conn.prepare(&format!("PRAGMA table_info({table})")) {
            Ok(statement) => statement,
            Err(_) => return Vec::new(),
        };
        let rows = statement.query_map([], |row| row.get::<_, String>(1));
        match rows {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn table_is_empty(conn: &Connection, table: &str) -> bool {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get::<_, i64>(0)
        })
        .map(|count| count == 0)
        .unwrap_or(true)
    }

    fn apply_schema(&self) -> anyhow::Result<()> {
        let mut conn = self.conn();
        let version = Self::user_version(&conn);
        if version >= SCHEMA_VERSION {
            return Ok(());
        }
        let tx = conn.transaction()?;
        if version == 0 {
            tx.execute_batch(SCHEMA_SQL)?;
            tx.execute_batch(NOTES_TABLE_SQL)?;
        } else if version == 1 {
            tx.execute_batch(NOTES_TABLE_SQL)?;
        }
        if version < 3 {
            tx.execute_batch(COUNTDOWNS_TABLE_SQL)?;
            tx.execute_batch(HOLIDAY_CACHE_TABLE_SQL)?;
        }
        if version < 4 {
            tx.execute_batch(FILE_INDEX_TABLE_SQL)?;
        }
        if (2..5).contains(&version) {
            tx.execute_batch("ALTER TABLE notes ADD COLUMN category TEXT NOT NULL DEFAULT ''")?;
        }
        if version < 6 {
            tx.execute_batch(QUICK_SITES_TABLE_SQL)?;
        }
        if version < 7 {
            tx.execute_batch(QUICK_SITE_GROUPS_TABLE_SQL)?;
        }
        if (6..8).contains(&version) {
            tx.execute_batch(
                "ALTER TABLE quick_sites ADD COLUMN targets TEXT NOT NULL DEFAULT ''",
            )?;
        }
        if version < 8 {
            let mut statement = tx
                .prepare("SELECT id, browser_id, profile_id FROM quick_sites WHERE targets = ''")?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .filter_map(|row| row.ok())
                .collect::<Vec<_>>();
            drop(statement);
            for (id, browser_id, profile_id) in rows {
                let browser = crate::models::normalize_browser_id(&browser_id);
                let profile = crate::models::normalize_profile_id(&profile_id, &browser);
                let targets = serde_json::json!([{ "browserId": browser, "profileId": profile }]);
                tx.execute(
                    "UPDATE quick_sites SET targets = ? WHERE id = ?",
                    rusqlite::params![targets.to_string(), id],
                )?;
            }
        }
        if (1..9).contains(&version) {
            tx.execute_batch(WATCHLIST_TABLE_SQL)?;
            let columns = Self::table_columns(&tx, "watchlist");
            if !columns.iter().any(|column| column == "shares") {
                tx.execute_batch(
                    "ALTER TABLE watchlist ADD COLUMN shares REAL NOT NULL DEFAULT 0",
                )?;
            }
            if !columns.iter().any(|column| column == "cost") {
                tx.execute_batch("ALTER TABLE watchlist ADD COLUMN cost REAL NOT NULL DEFAULT 0")?;
            }
        }
        if version < 10 {
            tx.execute_batch(GOLD_HOLDING_TABLE_SQL)?;
        }
        if version < 11 {
            tx.execute_batch(WATER_TABLES_SQL)?;
        }
        if version < 12 {
            tx.execute_batch(CALENDAR_EVENTS_TABLE_SQL)?;
        }
        if version < 13 {
            tx.execute_batch(MARKET_ALERTS_TABLE_SQL)?;
        }
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        Ok(())
    }

    fn migrate_legacy(&self, dir: &Path) -> anyhow::Result<()> {
        self.migrate_alarms(&dir.join("alarms.json"))?;
        self.migrate_market(&dir.join("market.json"))?;
        Ok(())
    }

    fn archive_file(path: &Path) {
        let backup = path.with_extension("json.bak");
        if let Err(error) = fs::rename(path, &backup) {
            eprintln!("备份旧数据文件失败: {error}");
        }
    }

    fn migrate_alarms(&self, path: &Path) -> anyhow::Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let conn = self.conn();
        if !Self::table_is_empty(&conn, "alarms") {
            return Ok(());
        }
        let text = fs::read_to_string(path)?;
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("读取旧提醒数据失败: {error}");
                return Ok(());
            }
        };
        let Some(items) = value.as_array() else {
            eprintln!("旧提醒数据结构不符，跳过导入");
            return Ok(());
        };
        conn.execute_batch("BEGIN")?;
        let result = (|| -> anyhow::Result<()> {
            for item in items {
                let alarm = normalize_alarm_value(item);
                conn.execute(
                    r#"INSERT INTO alarms (
                        id, label, time, repeat, weekdays, interval_value,
                        interval_unit, next_fire_at, enabled, created_at, last_fired_at
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
                    rusqlite::params![
                        alarm.id,
                        alarm.label,
                        alarm.time,
                        alarm.repeat,
                        serde_json::to_string(&alarm.weekdays)?,
                        alarm.interval_value,
                        alarm.interval_unit,
                        alarm.next_fire_at,
                        if alarm.enabled { 1 } else { 0 },
                        alarm.created_at,
                        alarm.last_fired_at
                    ],
                )?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT")?;
                drop(conn);
                Self::archive_file(path);
                Ok(())
            }
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    fn migrate_market(&self, path: &Path) -> anyhow::Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let conn = self.conn();
        if !Self::table_is_empty(&conn, "watchlist") || !Self::table_is_empty(&conn, "settings") {
            return Ok(());
        }
        let text = fs::read_to_string(path)?;
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("读取旧行情数据失败: {error}");
                return Ok(());
            }
        };
        let Some(watchlist) = value.get("watchlist").and_then(Value::as_array) else {
            eprintln!("旧行情数据结构不符，跳过导入");
            return Ok(());
        };
        let settings = normalize_market_settings(value.get("settings"));
        conn.execute_batch("BEGIN")?;
        let result = (|| -> anyhow::Result<()> {
            for item in watchlist {
                let Some(item) = normalize_market_item(item) else {
                    continue;
                };
                conn.execute(
                    r#"INSERT INTO watchlist (
                        symbol, code, market, name, added_at, sort_order, shares, cost
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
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
                )?;
            }
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?, ?)",
                rusqlite::params!["paused", settings.paused.to_string()],
            )?;
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?, ?)",
                rusqlite::params!["lastPage", serde_json::to_string(&settings.last_page)?],
            )?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT")?;
                drop(conn);
                Self::archive_file(path);
                Ok(())
            }
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    /// 读取 settings 表中的原始字符串值
    pub fn read_setting(&self, key: &str) -> Option<String> {
        self.conn()
            .query_row("SELECT value FROM settings WHERE key = ?", [key], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    /// 写入 settings 表中的原始字符串值
    pub fn write_setting(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.conn().execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }
}

/// 打开数据库：优先复用 Electron 旧 userData，其次使用 Tauri 数据目录。
pub fn resolve_database_path(app_data_dir: &Path) -> PathBuf {
    let legacy = legacy_user_data_dirs();
    for dir in legacy {
        let candidate = dir.join("office-software.db");
        if candidate.exists() {
            return candidate;
        }
    }
    app_data_dir.join("office-software.db")
}

fn legacy_user_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        #[cfg(target_os = "macos")]
        {
            dirs.push(
                home.join("Library")
                    .join("Application Support")
                    .join("reminder-app"),
            );
        }
        #[cfg(target_os = "linux")]
        {
            dirs.push(home.join(".config").join("reminder-app"));
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
        dirs.push(appdata.join("reminder-app"));
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("reminder-db-test-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn creates_latest_schema() {
        let dir = temp_dir("schema");
        let db = Db::open(&dir.join("office-software.db")).unwrap();
        let conn = db.conn();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        for table in [
            "alarms",
            "watchlist",
            "settings",
            "notes",
            "countdowns",
            "holiday_cache",
            "file_index",
            "quick_sites",
            "quick_site_groups",
            "gold_holding",
            "water_settings",
            "water_records",
            "calendar_events",
            "market_alerts",
        ] {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 1, "missing table {table}");
        }
        drop(conn);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn imports_legacy_json() {
        let dir = temp_dir("legacy");
        fs::write(
            dir.join("alarms.json"),
            serde_json::to_string(&serde_json::json!([
                { "id": "a1", "label": "喝水", "time": "09:00", "repeat": "daily",
                  "weekdays": [], "intervalValue": 0, "intervalUnit": "minutes",
                  "nextFireAt": null, "enabled": true, "createdAt": 1, "lastFiredAt": null }
            ]))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("market.json"),
            serde_json::to_string(&serde_json::json!({
                "watchlist": [{ "code": "600519", "name": "贵州茅台", "addedAt": 1, "sortOrder": 0, "shares": 10, "cost": 1500 }],
                "settings": { "paused": true, "lastPage": "market" }
            }))
            .unwrap(),
        )
        .unwrap();
        let db = Db::open(&dir.join("office-software.db")).unwrap();
        let conn = db.conn();
        let alarms: i64 = conn
            .query_row("SELECT COUNT(*) FROM alarms", [], |row| row.get(0))
            .unwrap();
        assert_eq!(alarms, 1);
        let watches: i64 = conn
            .query_row("SELECT COUNT(*) FROM watchlist", [], |row| row.get(0))
            .unwrap();
        assert_eq!(watches, 1);
        assert!(dir.join("alarms.json.bak").exists());
        assert!(dir.join("market.json.bak").exists());
        drop(conn);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn upgrades_v1_database() {
        let dir = temp_dir("upgrade");
        let path = dir.join("office-software.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE alarms (id TEXT PRIMARY KEY, label TEXT NOT NULL DEFAULT '', time TEXT NOT NULL DEFAULT '',
                 repeat TEXT NOT NULL DEFAULT 'none', weekdays TEXT NOT NULL DEFAULT '[]',
                 interval_value INTEGER NOT NULL DEFAULT 0, interval_unit TEXT NOT NULL DEFAULT 'minutes',
                 next_fire_at INTEGER, enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL,
                 last_fired_at INTEGER);
                 CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE watchlist (symbol TEXT PRIMARY KEY, code TEXT NOT NULL, market TEXT NOT NULL,
                 name TEXT NOT NULL DEFAULT '', added_at INTEGER NOT NULL, sort_order INTEGER NOT NULL DEFAULT 0);
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let conn = db.conn();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let columns = Db::table_columns(&conn, "watchlist");
        assert!(columns.contains(&"shares".to_string()));
        assert!(columns.contains(&"cost".to_string()));
        drop(conn);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }
}
