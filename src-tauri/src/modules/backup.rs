use crate::db::{Db, SCHEMA_VERSION};
use anyhow::{anyhow, bail, Result};
use parking_lot::MutexGuard;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 导入时需要跳过的可重建缓存表。
pub const IGNORED_IMPORT_TABLES: [&str; 1] = ["file_index"];

/// 业务表清单（含可重建缓存表，导入时通过 `IGNORED_IMPORT_TABLES` 过滤）。
const BUSINESS_TABLES: [&str; 14] = [
    "alarms",
    "notes",
    "countdowns",
    "quick_sites",
    "quick_site_groups",
    "watchlist",
    "gold_holding",
    "water_settings",
    "water_records",
    "calendar_events",
    "market_alerts",
    "settings",
    "holiday_cache",
    "file_index",
];

fn import_tables() -> Vec<&'static str> {
    BUSINESS_TABLES
        .iter()
        .copied()
        .filter(|table| !IGNORED_IMPORT_TABLES.contains(table))
        .collect()
}

/// 冲突处理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictStrategy {
    Merge,
    Replace,
}

impl ConflictStrategy {
    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("replace") {
            Self::Replace
        } else {
            Self::Merge
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Replace => "replace",
        }
    }
}

/// 导入导出过程中的进度事件。
#[derive(Debug, Clone)]
pub struct BackupProgress {
    /// preparing / transferring / validating / backing-up / importing / finalizing
    pub stage: &'static str,
    /// 0-100
    pub percent: i64,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct TableImportReport {
    pub table: String,
    pub imported: i64,
    pub skipped: i64,
}

#[derive(Debug, Clone)]
pub struct ExportOutcome {
    pub file_path: PathBuf,
    pub bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ImportOutcome {
    pub backup_path: PathBuf,
    pub tables: Vec<TableImportReport>,
    pub imported: i64,
    pub skipped: i64,
}

/// 将当前数据库在线导出到 `target`，返回导出文件信息。
pub fn export_database(
    db: &Db,
    target: &Path,
    progress: &mut dyn FnMut(BackupProgress),
) -> Result<ExportOutcome> {
    progress(BackupProgress {
        stage: "preparing",
        percent: 2,
        message: "正在准备导出数据库".to_string(),
    });

    if let Some(current) = db.path() {
        if same_file(current, target) {
            bail!("导出失败：不能覆盖当前正在使用的数据库文件，请选择其它位置");
        }
    }

    let partial = partial_path(target)?;
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|error| anyhow!("导出失败：无法创建目标目录（{error}）"))?;
        }
    }
    let _ = fs::remove_file(&partial);

    if let Err(error) = write_snapshot(db, &partial, progress) {
        let _ = fs::remove_file(&partial);
        return Err(error);
    }

    progress(BackupProgress {
        stage: "finalizing",
        percent: 98,
        message: "正在写入导出文件".to_string(),
    });

    if target.exists() {
        if let Err(error) = fs::remove_file(target) {
            let _ = fs::remove_file(&partial);
            return Err(anyhow!("导出失败：无法覆盖已有文件（{error}）"));
        }
    }
    if let Err(error) = fs::rename(&partial, target) {
        let _ = fs::remove_file(&partial);
        bail!("导出失败：无法写入目标文件（{error}）");
    }

    let bytes = fs::metadata(target).map(|meta| meta.len()).unwrap_or(0);
    Ok(ExportOutcome {
        file_path: target.to_path_buf(),
        bytes,
    })
}

fn write_snapshot(db: &Db, partial: &Path, progress: &mut dyn FnMut(BackupProgress)) -> Result<()> {
    enum Source<'a> {
        Guard(MutexGuard<'a, Connection>),
        Owned(Connection),
    }

    impl Source<'_> {
        fn connection(&self) -> &Connection {
            match self {
                Source::Guard(guard) => &**guard,
                Source::Owned(conn) => conn,
            }
        }
    }

    // 文件数据库使用独立只读连接，避免长时间占用主连接锁；内存库只能复用主连接。
    let source = match db.path() {
        Some(path) => {
            let conn = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|error| anyhow!("导出失败：无法读取当前数据库（{error}）"))?;
            conn.busy_timeout(Duration::from_millis(5000))
                .map_err(|error| anyhow!("导出失败：设置数据库超时失败（{error}）"))?;
            Source::Owned(conn)
        }
        None => Source::Guard(db.conn()),
    };

    {
        let mut destination = Connection::open(partial)
            .map_err(|error| anyhow!("导出失败：无法创建导出文件（{error}）"))?;
        let backup = Backup::new(source.connection(), &mut destination)
            .map_err(|error| anyhow!("导出失败：无法启动数据库备份（{error}）"))?;
        let mut retries = 0u32;
        loop {
            let step = backup
                .step(512)
                .map_err(|error| anyhow!("导出失败：复制数据时出错（{error}）"))?;
            let snapshot = backup.progress();
            let percent = if snapshot.pagecount > 0 {
                let done = i64::from(snapshot.pagecount - snapshot.remaining);
                5 + done * 90 / i64::from(snapshot.pagecount)
            } else if step == StepResult::Done {
                95
            } else {
                5
            };
            progress(BackupProgress {
                stage: "transferring",
                percent: percent.clamp(5, 95),
                message: "正在复制数据库内容".to_string(),
            });
            match step {
                StepResult::Done => break,
                StepResult::More => retries = 0,
                StepResult::Busy | StepResult::Locked => {
                    retries += 1;
                    if retries > 50 {
                        bail!("导出失败：数据库繁忙，请稍后重试");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                other => bail!("导出失败：复制数据时遇到未知状态（{other:?}）"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    progress(BackupProgress {
        stage: "validating",
        percent: 96,
        message: "正在校验导出文件".to_string(),
    });

    let check = Connection::open_with_flags(partial, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| anyhow!("导出失败：无法校验导出文件（{error}）"))?;
    let integrity: String = check
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|error| anyhow!("导出失败：导出文件损坏（{error}）"))?;
    if integrity != "ok" {
        bail!("导出失败：导出文件完整性校验未通过");
    }
    let version: i64 = check
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|error| anyhow!("导出失败：无法读取导出文件版本（{error}）"))?;
    if version != SCHEMA_VERSION {
        bail!("导出失败：导出文件版本异常（{version}），请重试");
    }
    Ok(())
}

/// 从 `source` 导入数据到当前数据库，导入前会自动备份当前数据。
pub fn import_database(
    db: &Db,
    source: &Path,
    strategy: ConflictStrategy,
    backup_dir: &Path,
    progress: &mut dyn FnMut(BackupProgress),
) -> Result<ImportOutcome> {
    apply_import(db, source, strategy, backup_dir, progress, None)
}

fn apply_import(
    db: &Db,
    source: &Path,
    strategy: ConflictStrategy,
    backup_dir: &Path,
    progress: &mut dyn FnMut(BackupProgress),
    fail_after: Option<usize>,
) -> Result<ImportOutcome> {
    if let Some(current) = db.path() {
        if same_file(current, source) {
            bail!("导入失败：不能导入当前正在使用的数据库文件");
        }
    }

    let metadata =
        fs::metadata(source).map_err(|_| anyhow!("导入失败：备份文件不存在或无法读取"))?;
    if !metadata.is_file() {
        bail!("导入失败：所选路径不是有效的备份文件");
    }
    if metadata.len() == 0 {
        bail!("导入失败：备份文件为空");
    }

    progress(BackupProgress {
        stage: "validating",
        percent: 3,
        message: "正在检查备份文件".to_string(),
    });

    let source_conn = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| anyhow!("导入失败：无法打开备份文件（{error}）"))?;
    source_conn
        .busy_timeout(Duration::from_millis(5000))
        .map_err(|error| anyhow!("导入失败：设置数据库超时失败（{error}）"))?;

    let integrity: String = source_conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|error| anyhow!("导入失败：备份文件已损坏（{error}）"))?;
    if integrity != "ok" {
        bail!("导入失败：备份文件已损坏，无法恢复");
    }

    let version: i64 = source_conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|error| anyhow!("导入失败：无法读取备份文件版本（{error}）"))?;
    if version != SCHEMA_VERSION {
        bail!(
            "导入失败：备份版本不兼容（备份版本 {version}，当前版本 {SCHEMA_VERSION}），或文件已损坏"
        );
    }

    // 导入前自动备份当前数据，失败则中止，避免用户无退路。
    progress(BackupProgress {
        stage: "backing-up",
        percent: 10,
        message: "正在备份当前数据".to_string(),
    });
    fs::create_dir_all(backup_dir)
        .map_err(|error| anyhow!("导入失败：无法创建备份目录（{error}）"))?;
    let backup_path = auto_backup_path(backup_dir);
    {
        let mut mapped = |item: BackupProgress| {
            progress(BackupProgress {
                stage: "backing-up",
                percent: 10 + item.percent.clamp(0, 100) * 20 / 100,
                message: item.message,
            });
        };
        export_database(db, &backup_path, &mut mapped)?;
    }
    progress(BackupProgress {
        stage: "backing-up",
        percent: 30,
        message: "当前数据已备份".to_string(),
    });

    let tables = import_tables();
    let total = tables.len();

    // 单一主连接锁内完成结构校验、ATTACH、事务与提交。
    let conn = db.conn();

    for table in &tables {
        let main_columns = table_columns(&conn, table);
        if main_columns.is_empty() {
            bail!("导入失败：当前数据库缺少数据表 {table}");
        }
        let source_columns = table_columns(&source_conn, table);
        if source_columns.is_empty() {
            bail!("导入失败：备份文件缺少数据表 {table}");
        }
        if main_columns != source_columns {
            bail!("导入失败：备份文件的数据表结构与当前版本不一致（{table}）");
        }
    }

    let source_text = source.to_string_lossy().to_string();
    conn.execute("ATTACH DATABASE ?1 AS backup_src", [source_text.as_str()])
        .map_err(|error| anyhow!("导入失败：无法挂载备份文件（{error}）"))?;
    // query_only 是连接级开关，经由已挂载 schema 设置后需立即复位，
    // 否则会阻塞对 main 的写入；挂载源本身只用于读取，不会被写入。
    if let Err(error) =
        conn.execute_batch("PRAGMA backup_src.query_only = ON; PRAGMA main.query_only = OFF;")
    {
        let _ = conn.execute_batch("DETACH DATABASE backup_src");
        bail!("导入失败：无法只读挂载备份文件（{error}）");
    }

    let result = (|| -> Result<Vec<TableImportReport>> {
        conn.execute_batch("BEGIN IMMEDIATE")
            .map_err(|error| anyhow!("导入失败：无法开始事务（{error}）"))?;

        if matches!(strategy, ConflictStrategy::Replace) {
            for table in &tables {
                conn.execute_batch(&format!("DELETE FROM main.\"{table}\""))
                    .map_err(|error| anyhow!("导入失败：清空数据表 {table} 时出错（{error}）"))?;
            }
        }

        let mut reports = Vec::with_capacity(total);
        for (index, table) in tables.iter().enumerate() {
            if fail_after == Some(index) {
                bail!("导入失败：写入数据时发生错误，已回滚");
            }

            let source_rows: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM backup_src.\"{table}\""),
                    [],
                    |row| row.get(0),
                )
                .map_err(|error| anyhow!("导入失败：读取数据表 {table} 时出错（{error}）"))?;

            let sql = match strategy {
                ConflictStrategy::Merge => format!(
                    "INSERT OR IGNORE INTO main.\"{table}\" SELECT * FROM backup_src.\"{table}\""
                ),
                ConflictStrategy::Replace => format!(
                    "INSERT OR REPLACE INTO main.\"{table}\" SELECT * FROM backup_src.\"{table}\""
                ),
            };
            conn.execute(&sql, [])
                .map_err(|error| anyhow!("导入失败：写入数据表 {table} 时出错（{error}）"))?;

            let imported = match strategy {
                ConflictStrategy::Merge => conn.changes() as i64,
                ConflictStrategy::Replace => source_rows,
            };
            let skipped = match strategy {
                ConflictStrategy::Merge => (source_rows - imported).max(0),
                ConflictStrategy::Replace => 0,
            };

            let percent = 30 + (index as i64 + 1) * 65 / total as i64;
            progress(BackupProgress {
                stage: "importing",
                percent: percent.min(95),
                message: format!("正在导入 {table}：新增 {imported} 行，跳过 {skipped} 行"),
            });

            reports.push(TableImportReport {
                table: (*table).to_string(),
                imported,
                skipped,
            });
        }
        Ok(reports)
    })();

    match result {
        Ok(reports) => {
            if let Err(error) = conn.execute_batch("COMMIT") {
                let _ = conn.execute_batch("ROLLBACK");
                let _ = conn.execute_batch("DETACH DATABASE backup_src");
                bail!("导入失败：提交数据时出错（{error}）");
            }
            let _ = conn.execute_batch("DETACH DATABASE backup_src");
            drop(conn);

            progress(BackupProgress {
                stage: "finalizing",
                percent: 100,
                message: "导入完成".to_string(),
            });

            let imported = reports.iter().map(|item| item.imported).sum();
            let skipped = reports.iter().map(|item| item.skipped).sum();
            Ok(ImportOutcome {
                backup_path,
                tables: reports,
                imported,
                skipped,
            })
        }
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            let _ = conn.execute_batch("DETACH DATABASE backup_src");
            drop(conn);
            Err(error)
        }
    }
}

fn partial_path(target: &Path) -> Result<PathBuf> {
    let name = target
        .file_name()
        .ok_or_else(|| anyhow!("导出失败：目标路径无效"))?;
    let mut partial = name.to_os_string();
    partial.push(".part");
    Ok(target.with_file_name(partial))
}

fn table_columns(conn: &Connection, table: &str) -> Vec<String> {
    let sql = format!("PRAGMA table_info(\"{}\")", table.replace('"', "\"\""));
    let mut statement = match conn.prepare(&sql) {
        Ok(statement) => statement,
        Err(_) => return Vec::new(),
    };
    let columns = match statement.query_map([], |row| row.get::<_, String>(1)) {
        Ok(rows) => rows.filter_map(|row| row.ok()).collect(),
        Err(_) => Vec::new(),
    };
    columns
}

fn auto_backup_path(dir: &Path) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let base = dir.join(format!("office-software-auto-{stamp}.db"));
    if !base.exists() {
        return base;
    }
    for index in 2..1000 {
        let candidate = dir.join(format!("office-software-auto-{stamp}-{index}.db"));
        if !candidate.exists() {
            return candidate;
        }
    }
    base
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (normalized_path(a), normalized_path(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// 规范化路径：存在时取规范路径，不存在时用父目录规范路径 + 文件名。
fn normalized_path(path: &Path) -> Option<PathBuf> {
    if let Ok(canonical) = fs::canonicalize(path) {
        return Some(canonical);
    }
    let parent = path.parent()?;
    let name = path.file_name()?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    fs::canonicalize(parent).ok().map(|dir| dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "office-backup-test-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn insert_note(conn: &Connection, id: &str, title: &str, content: &str) {
        conn.execute(
            "INSERT INTO notes (id, title, content, color, category, pinned, created_at, updated_at) \
             VALUES (?, ?, ?, 'default', '', 0, 1, 1)",
            rusqlite::params![id, title, content],
        )
        .unwrap();
    }

    fn count_rows(conn: &Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
            row.get(0)
        })
        .unwrap()
    }

    fn table_counts(db: &Db) -> Vec<(String, i64)> {
        let conn = db.conn();
        import_tables()
            .iter()
            .map(|table| ((*table).to_string(), count_rows(&conn, table)))
            .collect()
    }

    #[test]
    fn exports_database_snapshot() {
        let dir = temp_dir("export");
        let db = Db::open(&dir.join("office-software.db")).unwrap();
        {
            let conn = db.conn();
            insert_note(&conn, "n1", "标题1", "内容1");
            insert_note(&conn, "n2", "标题2", "内容2");
            conn.execute(
                "INSERT INTO watchlist (symbol, code, market, name, added_at, sort_order, shares, cost) \
                 VALUES ('SH600000', '600000', 'sh', '浦发银行', 1, 0, 10, 8.5)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('theme', '\"dark\"')",
                [],
            )
            .unwrap();
        }

        let target = dir.join("exported.db");
        let mut percents = Vec::new();
        let outcome =
            export_database(&db, &target, &mut |item| percents.push(item.percent)).unwrap();

        assert!(outcome.file_path.exists());
        assert!(outcome.bytes > 0);
        assert!(percents.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(percents.last().copied().unwrap_or(0) >= 95);
        assert!(!dir.join("exported.db.part").exists());

        let exported = Connection::open(&target).unwrap();
        let version: i64 = exported
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(count_rows(&exported, "notes"), 2);
        assert_eq!(count_rows(&exported, "watchlist"), 1);
        assert_eq!(count_rows(&exported, "settings"), 1);

        drop(exported);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn merges_imported_rows() {
        let dir = temp_dir("merge");
        let target = Db::open(&dir.join("target.db")).unwrap();
        {
            let conn = target.conn();
            insert_note(&conn, "same", "目标标题", "目标内容");
            insert_note(&conn, "target-only", "目标独有", "");
        }

        let source_path = dir.join("source.db");
        let source = Db::open(&source_path).unwrap();
        {
            let conn = source.conn();
            insert_note(&conn, "same", "源标题", "源内容");
            insert_note(&conn, "source-only", "源独有", "");
        }
        drop(source);

        let backup_dir = dir.join("backups");
        let mut percents = Vec::new();
        let outcome = import_database(
            &target,
            &source_path,
            ConflictStrategy::Merge,
            &backup_dir,
            &mut |item| percents.push(item.percent),
        )
        .unwrap();

        let conn = target.conn();
        assert_eq!(count_rows(&conn, "notes"), 3);
        let title: String = conn
            .query_row("SELECT title FROM notes WHERE id = 'same'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "目标标题");
        let source_title: String = conn
            .query_row(
                "SELECT title FROM notes WHERE id = 'source-only'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(source_title, "源独有");
        drop(conn);

        let report = outcome
            .tables
            .iter()
            .find(|item| item.table == "notes")
            .unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(report.skipped, 1);
        assert_eq!(outcome.imported, 1);
        assert_eq!(outcome.skipped, 1);
        assert!(outcome.backup_path.exists());
        assert!(percents.last().copied().unwrap_or(0) >= 95);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn replaces_imported_rows() {
        let dir = temp_dir("replace");
        let target = Db::open(&dir.join("target.db")).unwrap();
        {
            let conn = target.conn();
            insert_note(&conn, "n1", "旧标题1", "");
            insert_note(&conn, "n2", "旧标题2", "");
        }

        let source_path = dir.join("source.db");
        let source = Db::open(&source_path).unwrap();
        {
            let conn = source.conn();
            insert_note(&conn, "s1", "新标题", "");
        }
        drop(source);

        let backup_dir = dir.join("backups");
        let outcome = import_database(
            &target,
            &source_path,
            ConflictStrategy::Replace,
            &backup_dir,
            &mut |_| {},
        )
        .unwrap();

        let conn = target.conn();
        assert_eq!(count_rows(&conn, "notes"), 1);
        let id: String = conn
            .query_row("SELECT id FROM notes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(id, "s1");
        drop(conn);

        let report = outcome
            .tables
            .iter()
            .find(|item| item.table == "notes")
            .unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(report.skipped, 0);
        assert_eq!(outcome.skipped, 0);
        assert_eq!(outcome.imported, 1);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_invalid_backup_files() {
        let dir = temp_dir("invalid");
        let target = Db::open(&dir.join("target.db")).unwrap();
        {
            let conn = target.conn();
            insert_note(&conn, "keep", "保留", "内容");
        }
        let backup_dir = dir.join("backups");

        let text_file = dir.join("not-a-database.db");
        fs::write(&text_file, b"this is not a sqlite database").unwrap();
        let result = import_database(
            &target,
            &text_file,
            ConflictStrategy::Merge,
            &backup_dir,
            &mut |_| {},
        );
        assert!(result.is_err());

        let old_path = dir.join("old-version.db");
        {
            let old = Db::open(&old_path).unwrap();
            old.conn().pragma_update(None, "user_version", 12).unwrap();
        }
        let result = import_database(
            &target,
            &old_path,
            ConflictStrategy::Merge,
            &backup_dir,
            &mut |_| {},
        );
        assert!(result.is_err());

        let conn = target.conn();
        assert_eq!(count_rows(&conn, "notes"), 1);
        let title: String = conn
            .query_row("SELECT title FROM notes WHERE id = 'keep'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "保留");
        drop(conn);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rolls_back_failed_import() {
        let dir = temp_dir("rollback");
        let target = Db::open(&dir.join("target.db")).unwrap();

        let source_path = dir.join("source.db");
        let source = Db::open(&source_path).unwrap();
        {
            let conn = source.conn();
            conn.execute(
                "INSERT INTO alarms (id, label, time, repeat, weekdays, interval_value, interval_unit, \
                 next_fire_at, enabled, created_at, last_fired_at) \
                 VALUES ('a1', '喝水', '09:00', 'daily', '[]', 0, 'minutes', NULL, 1, 1, NULL)",
                [],
            )
            .unwrap();
            insert_note(&conn, "n1", "标题", "内容");
        }
        drop(source);

        let before = table_counts(&target);
        let backup_dir = dir.join("backups");
        let result = apply_import(
            &target,
            &source_path,
            ConflictStrategy::Merge,
            &backup_dir,
            &mut |_| {},
            Some(2),
        );
        assert!(result.is_err());
        assert_eq!(before, table_counts(&target));

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn parses_conflict_strategy() {
        assert_eq!(
            ConflictStrategy::parse("replace"),
            ConflictStrategy::Replace
        );
        assert_eq!(
            ConflictStrategy::parse("REPLACE"),
            ConflictStrategy::Replace
        );
        assert_eq!(ConflictStrategy::parse("merge"), ConflictStrategy::Merge);
        assert_eq!(ConflictStrategy::parse("other"), ConflictStrategy::Merge);
        assert_eq!(ConflictStrategy::Replace.as_str(), "replace");
        assert_eq!(ConflictStrategy::Merge.as_str(), "merge");
    }

    #[test]
    fn export_refuses_current_database_file() {
        let dir = temp_dir("export-same");
        let path = dir.join("office-software.db");
        let db = Db::open(&path).unwrap();
        {
            let conn = db.conn();
            insert_note(&conn, "keep", "保留", "内容");
        }

        let result = export_database(&db, &path, &mut |_| {});
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("当前正在使用的数据库文件"));

        let conn = db.conn();
        assert_eq!(count_rows(&conn, "notes"), 1);
        drop(conn);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn export_overwrites_existing_target_and_cleans_partial() {
        let dir = temp_dir("export-overwrite");
        let db = Db::open(&dir.join("office-software.db")).unwrap();
        {
            let conn = db.conn();
            insert_note(&conn, "n1", "标题", "内容");
        }

        let target = dir.join("existing.db");
        fs::write(&target, b"old-backup").unwrap();
        let partial = partial_path(&target).unwrap();
        fs::write(&partial, b"stale-partial").unwrap();

        let outcome = export_database(&db, &target, &mut |_| {}).unwrap();
        assert!(outcome.bytes > 0);
        assert!(!partial.exists());

        let exported = Connection::open(&target).unwrap();
        assert_eq!(count_rows(&exported, "notes"), 1);
        drop(exported);

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn import_refuses_current_database_file() {
        let dir = temp_dir("import-same");
        let path = dir.join("office-software.db");
        let db = Db::open(&path).unwrap();
        {
            let conn = db.conn();
            insert_note(&conn, "keep", "保留", "内容");
        }

        let result = import_database(
            &db,
            &path,
            ConflictStrategy::Merge,
            &dir.join("backups"),
            &mut |_| {},
        );
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("不能导入当前正在使用的数据库文件"));

        let conn = db.conn();
        assert_eq!(count_rows(&conn, "notes"), 1);
        drop(conn);
        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn import_rejects_missing_table_without_changes() {
        let dir = temp_dir("missing-table");
        let target = Db::open(&dir.join("target.db")).unwrap();
        {
            let conn = target.conn();
            insert_note(&conn, "keep", "保留", "内容");
        }

        let source_path = dir.join("source.db");
        let source = Db::open(&source_path).unwrap();
        {
            let conn = source.conn();
            insert_note(&conn, "s1", "源数据", "");
            conn.execute_batch("DROP TABLE water_settings").unwrap();
        }
        drop(source);

        let result = import_database(
            &target,
            &source_path,
            ConflictStrategy::Merge,
            &dir.join("backups"),
            &mut |_| {},
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("缺少数据表"));

        let conn = target.conn();
        assert_eq!(count_rows(&conn, "notes"), 1);
        let title: String = conn
            .query_row("SELECT title FROM notes WHERE id = 'keep'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "保留");
        drop(conn);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn replace_import_rolls_back_on_failure() {
        let dir = temp_dir("replace-rollback");
        let target = Db::open(&dir.join("target.db")).unwrap();
        {
            let conn = target.conn();
            insert_note(&conn, "keep", "保留", "内容");
        }

        let source_path = dir.join("source.db");
        let source = Db::open(&source_path).unwrap();
        {
            let conn = source.conn();
            insert_note(&conn, "s1", "源数据", "");
        }
        drop(source);

        let before = table_counts(&target);
        let result = apply_import(
            &target,
            &source_path,
            ConflictStrategy::Replace,
            &dir.join("backups"),
            &mut |_| {},
            Some(2),
        );
        assert!(result.is_err());
        assert_eq!(before, table_counts(&target));

        let conn = target.conn();
        let title: String = conn
            .query_row("SELECT title FROM notes WHERE id = 'keep'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "保留");
        drop(conn);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn import_skips_file_index_and_merges_settings() {
        let dir = temp_dir("ignored-table");
        let target = Db::open(&dir.join("target.db")).unwrap();
        {
            let conn = target.conn();
            conn.execute(
                "INSERT INTO file_index (path, root, name, name_lower, dir, extension, kind, size, modified_at, run_token) \
                 VALUES ('target-only', '/', 'target-only', 'target-only', '/', 'txt', 'document', 0, 0, 0)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('app', '\"target\"')",
                [],
            )
            .unwrap();
        }

        let source_path = dir.join("source.db");
        let source = Db::open(&source_path).unwrap();
        {
            let conn = source.conn();
            conn.execute(
                "INSERT INTO file_index (path, root, name, name_lower, dir, extension, kind, size, modified_at, run_token) \
                 VALUES ('source-only', '/', 'source-only', 'source-only', '/', 'txt', 'document', 0, 0, 0)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('app', '\"source\"')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('theme', '\"dark\"')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO holiday_cache (year, payload, fetched_at) VALUES (2026, '[]', 1)",
                [],
            )
            .unwrap();
        }
        drop(source);

        let outcome = import_database(
            &target,
            &source_path,
            ConflictStrategy::Merge,
            &dir.join("backups"),
            &mut |_| {},
        )
        .unwrap();

        assert!(outcome.tables.iter().all(|item| item.table != "file_index"));
        assert!(IGNORED_IMPORT_TABLES.contains(&"file_index"));

        let conn = target.conn();
        assert_eq!(count_rows(&conn, "file_index"), 1);
        let path: String = conn
            .query_row("SELECT path FROM file_index", [], |row| row.get(0))
            .unwrap();
        assert_eq!(path, "target-only");
        let app: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'app'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(app, "\"target\"");
        let theme: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'theme'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(theme, "\"dark\"");
        assert_eq!(count_rows(&conn, "holiday_cache"), 1);
        drop(conn);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_backup_contains_pre_import_snapshot() {
        let dir = temp_dir("auto-backup");
        let target = Db::open(&dir.join("target.db")).unwrap();
        {
            let conn = target.conn();
            insert_note(&conn, "keep", "导入前数据", "内容");
        }

        let source_path = dir.join("source.db");
        let source = Db::open(&source_path).unwrap();
        {
            let conn = source.conn();
            insert_note(&conn, "s1", "导入数据", "");
        }
        drop(source);

        let outcome = import_database(
            &target,
            &source_path,
            ConflictStrategy::Merge,
            &dir.join("backups"),
            &mut |_| {},
        )
        .unwrap();

        assert!(outcome.backup_path.exists());
        let backup = Connection::open(&outcome.backup_path).unwrap();
        let version: i64 = backup
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(count_rows(&backup, "notes"), 1);
        let title: String = backup
            .query_row("SELECT title FROM notes WHERE id = 'keep'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "导入前数据");
        let imported_count: i64 = backup
            .query_row("SELECT COUNT(*) FROM notes WHERE id = 's1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(imported_count, 0);
        drop(backup);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn exports_and_imports_large_dataset() {
        let dir = temp_dir("large");
        let source = Db::open(&dir.join("source.db")).unwrap();
        {
            let mut conn = source.conn();
            let tx = conn.transaction().unwrap();
            {
                let mut statement = tx
                    .prepare(
                        "INSERT INTO notes (id, title, content, color, category, pinned, created_at, updated_at) \
                         VALUES (?, ?, '', 'default', '', 0, 1, 1)",
                    )
                    .unwrap();
                for index in 0..10_000 {
                    statement
                        .execute(rusqlite::params![
                            format!("note-{index}"),
                            format!("标题{index}")
                        ])
                        .unwrap();
                }
            }
            {
                let mut statement = tx
                    .prepare(
                        "INSERT INTO water_records (id, amount_ml, drank_at, synced_at, created_at) \
                         VALUES (?, 250, ?, NULL, 1)",
                    )
                    .unwrap();
                for index in 0..10_000 {
                    statement
                        .execute(rusqlite::params![format!("water-{index}"), index as i64])
                        .unwrap();
                }
            }
            tx.commit().unwrap();
        }

        let export_path = dir.join("large-export.db");
        export_database(&source, &export_path, &mut |_| {}).unwrap();
        drop(source);

        let target = Db::open(&dir.join("target.db")).unwrap();
        let backup_dir = dir.join("backups");
        let mut last = 0;
        let outcome = import_database(
            &target,
            &export_path,
            ConflictStrategy::Merge,
            &backup_dir,
            &mut |item| last = item.percent,
        )
        .unwrap();

        assert!(last >= 95);
        assert_eq!(outcome.imported, 20_000);
        let conn = target.conn();
        assert_eq!(count_rows(&conn, "notes"), 10_000);
        assert_eq!(count_rows(&conn, "water_records"), 10_000);
        drop(conn);

        drop(target);
        let _ = fs::remove_dir_all(dir);
    }
}
