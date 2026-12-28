use std::path::PathBuf;

use rusqlite::{Connection, MAIN_DB};

use crate::error::{AppError, Result};
use crate::paths::AppPaths;

/// Entry 0 makes version 1 from an empty file, entry 1 makes version 2, and so on.
pub const UPGRADES: &[&str] = &[include_str!("schema.sql"), include_str!("views.sql")];
const BACKUPS_KEPT: usize = 3;

pub fn open(paths: &AppPaths) -> Result<Connection> {
    open_with(paths, UPGRADES)
}

/// Opens the database, backs it up once a day, and brings it up to date.
pub fn open_with(paths: &AppPaths, upgrades: &[&str]) -> Result<Connection> {
    let mut db = Connection::open(paths.database())?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    let version = version(&db)?;
    if version > upgrades.len() {
        return Err(AppError::DatabaseTooNew);
    }
    let health: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    if health != "ok" {
        return Err(AppError::Database(health));
    }
    db.pragma_update(None, "journal_mode", "WAL")?;
    db.pragma_update(None, "foreign_keys", true)?;
    if version > 0 {
        let today: String = db.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?;
        if version < upgrades.len() {
            let name = format!("library-{today}-before-v{}.db", upgrades.len());
            back_up(&db, paths, &name)?;
        }
        let daily = format!("library-{today}.db");
        if !paths.backups().join(&daily).exists() {
            back_up(&db, paths, &daily)?;
        }
    }
    for (done, sql) in upgrades.iter().enumerate().skip(version) {
        let change = db.transaction()?;
        change.execute_batch(sql)?;
        change.pragma_update(None, "user_version", done as i64 + 1)?;
        change.commit()?;
    }
    Ok(db)
}

pub fn version(db: &Connection) -> Result<usize> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    Ok(version.max(0) as usize)
}

fn back_up(db: &Connection, paths: &AppPaths, name: &str) -> Result<()> {
    let (file, part) = (
        paths.backups().join(name),
        paths.backups().join(format!("{name}.part")),
    );
    let _ = std::fs::remove_file(&part);
    db.backup(MAIN_DB, &part, None::<fn(rusqlite::backup::Progress)>)?;
    std::fs::rename(part, file)?;
    let all = backups(paths);
    for old in all.iter().skip(BACKUPS_KEPT) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// Every backup, newest first.
pub fn backups(paths: &AppPaths) -> Vec<PathBuf> {
    let mut all: Vec<_> = std::fs::read_dir(paths.backups())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|e| e == "db"))
        .map(|p| (p.metadata().and_then(|m| m.modified()).ok(), p))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, p)| p).collect()
}

/// Puts the newest backup in place. The damaged file is kept as `library-damaged.db`.
pub fn restore(paths: &AppPaths) -> Result<()> {
    let newest = backups(paths)
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Database("there is no backup to restore".into()))?;
    let current = paths.database();
    if current.exists() {
        std::fs::rename(&current, paths.root().join("library-damaged.db"))?;
    }
    // These belong to the damaged file and must not be applied to the backup.
    for extra in ["library.db-wal", "library.db-shm"] {
        let _ = std::fs::remove_file(paths.root().join(extra));
    }
    // Videos added after the backup will get new ids, which may be the same as their old ones.
    let made = std::fs::metadata(&newest)?.modified()?;
    for image in std::fs::read_dir(paths.root().join("thumbs"))?.flatten() {
        if image.metadata()?.modified()? > made {
            std::fs::remove_file(image.path())?;
        }
    }
    std::fs::copy(newest, current)?;
    Ok(())
}
