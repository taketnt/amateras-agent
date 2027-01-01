//! Shared setup for local SQLite stores. A caller requesting WAL supplies its journal policy.
use rusqlite::{Connection, Error};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

pub fn resolve_synchronous_level(raw: &Value) -> Option<u8> {
    match raw {
        Value::Bool(false) => Some(0),
        Value::Number(n) => n.as_u64().filter(|v| *v <= 3).map(|v| v as u8),
        Value::String(s) => match s.trim().to_ascii_uppercase().as_str() {
            "OFF" => Some(0),
            "NORMAL" => Some(1),
            "FULL" => Some(2),
            "EXTRA" => Some(3),
            text => text.parse::<u8>().ok().filter(|v| *v <= 3),
        },
        _ => None,
    }
}

pub fn is_sqlite_wal_reset_vulnerable(v: (u32, u32, u32)) -> bool {
    ((3, 7, 0)..(3, 51, 3)).contains(&v)
        && !((3, 50, 7)..(3, 51, 0)).contains(&v)
        && !((3, 44, 6)..(3, 45, 0)).contains(&v)
}

pub type JournalPolicy<'a> = &'a dyn Fn(&Connection) -> rusqlite::Result<()>;

pub struct Options<'a> {
    pub busy_timeout_ms: u32,
    pub apply_wal_with_fallback: Option<JournalPolicy<'a>>,
    pub wal_lock_retries: u8,
    pub foreign_keys: bool,
    pub synchronous_full: bool,
}

impl<'a> Options<'a> {
    pub fn new(policy: JournalPolicy<'a>) -> Self {
        Self {
            busy_timeout_ms: 5000,
            apply_wal_with_fallback: Some(policy),
            wal_lock_retries: 1,
            foreign_keys: false,
            synchronous_full: false,
        }
    }
}

pub fn open_db(
    path: &Path,
    options: &Options<'_>,
    initialize: impl FnOnce(&Connection) -> rusqlite::Result<()>,
) -> Result<Connection, Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_millis(options.busy_timeout_ms.into()))?;
    if let Some(apply) = options.apply_wal_with_fallback {
        for attempt in 0..options.wal_lock_retries {
            match apply(&conn) {
                Ok(()) => break,
                Err(e)
                    if attempt + 1 < options.wal_lock_retries
                        && e.to_string().eq_ignore_ascii_case("database is locked") =>
                {
                    std::thread::sleep(Duration::from_millis(10 << attempt.min(10)));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    if options.foreign_keys {
        conn.pragma_update(None, "foreign_keys", true)?;
    }
    if options.synchronous_full {
        conn.pragma_update(None, "synchronous", "FULL")?;
    }
    initialize(&conn)?;
    Ok(conn)
}

/// The schema definition comes from a compiled migration, never from user input.
pub fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    ddl: &'static str,
) -> rusqlite::Result<bool> {
    if table.is_empty() || column.is_empty() || ddl.contains(';') {
        return Err(Error::InvalidQuery);
    }
    let table = table.replace('"', "\"\"");
    match conn.execute(&format!("ALTER TABLE \"{table}\" ADD COLUMN {ddl}"), []) {
        Ok(_) => Ok(true),
        Err(Error::SqliteFailure(_, Some(msg)))
            if msg.to_lowercase().contains("duplicate column name") =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

pub const ORDERED_WAL_INCOMPAT_MARKERS: &[&str] =
    &["locking protocol", "not authorized", "disk i/o error"];

pub fn matches_cross_vm_fstypes(value: &str) -> bool {
    matches!(
        value,
        "virtiofs" | "fuse.virtiofs" | "9p" | "9p2000" | "9p2000.l" | "9p2000.u"
    )
}

pub fn matches_network_fs_fstypes(value: &str) -> bool {
    matches!(
        value,
        "nfs" | "nfs4" | "cifs" | "smb" | "smb2" | "smb3" | "sshfs" | "fuse.sshfs"
    )
}

pub const WAL_SIZE_LIMIT_BYTES: usize = 64 * 1024 * 1024;

crate::native::inputs::fields! {
    @module option_inputs;
    Database {
        journal_mode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn synchronous_settings_and_version_boundaries() {
        assert_eq!(resolve_synchronous_level(&json!(" full ")), Some(2));
        assert_eq!(resolve_synchronous_level(&json!(false)), Some(0));
        assert_eq!(resolve_synchronous_level(&json!(true)), None);
        assert_eq!(resolve_synchronous_level(&json!(4)), None);
        assert!(is_sqlite_wal_reset_vulnerable((3, 51, 2)));
        assert!(!is_sqlite_wal_reset_vulnerable((3, 51, 3)));
        assert!(!is_sqlite_wal_reset_vulnerable((3, 44, 6)));
    }

    #[test]
    fn concurrent_migration_is_idempotent() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute("CREATE TABLE tasks(id INTEGER)", [])?;
        assert!(add_column_if_missing(&db, "tasks", "title", "title TEXT")?);
        assert!(!add_column_if_missing(&db, "tasks", "title", "title TEXT")?);
        assert!(add_column_if_missing(&db, "absent", "id", "id INTEGER").is_err());
        Ok(())
    }
}
