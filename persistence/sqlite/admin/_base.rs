//! Local store administration. A file-bound handle opens no connection until an operation runs.
use crate::persistence::{
    core::{
        admin::{AdminResult, Facts, Holder},
        errors::PersistenceError,
        io_guard::check_storage_io,
    },
    sqlite::conversation::sessions::APP_ID,
};
use rusqlite::{Connection, OpenFlags};
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

/// The host supplies cross-process holder discovery and exclusive profile ownership.
pub trait ExclusiveLease {}
pub trait AdminHost: Send + Sync {
    fn holders(&self, path: &Path) -> AdminResult<Vec<Holder>>;
    fn deleted_sidecars(&self, path: &Path) -> AdminResult<Vec<Holder>>;
    fn wal_safe(&self, path: &Path) -> AdminResult<bool>;
    fn exclusive(&self, path: &Path) -> AdminResult<Box<dyn ExclusiveLease>>;
}

pub struct AdminFile {
    pub(crate) db_path: PathBuf,
    pub(crate) read_only: bool,
    pub(crate) host: Option<Box<dyn AdminHost>>,
}
pub(crate) fn fail(message: impl Into<String>) -> PersistenceError {
    PersistenceError::PermanentStoreError(message.into())
}
pub(crate) fn io_error(e: io::Error) -> PersistenceError {
    PersistenceError::StoreUnavailable(e.to_string())
}
pub(crate) fn sql(e: rusqlite::Error) -> PersistenceError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            PersistenceError::contention("SQLite store is busy")
        }
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => {
            PersistenceError::CorruptStoreError(e.to_string())
        }
        _ => PersistenceError::StoreUnavailable(e.to_string()),
    }
}
pub(crate) fn facts(v: serde_json::Value) -> Facts {
    v.as_object().cloned().unwrap_or_default()
}
pub(crate) fn timeout(s: f64) -> AdminResult<Duration> {
    if !s.is_finite() || !(0.0..=2147483.0).contains(&s) {
        return Err(fail("invalid timeout"));
    }
    Ok(Duration::from_secs_f64(s))
}
pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}
pub(crate) fn open(path: &Path, writable: bool, seconds: f64) -> AdminResult<Connection> {
    check_storage_io("SQLite admin").map_err(fail)?;
    if !path.symlink_metadata().map_err(io_error)?.is_file() {
        return Err(fail("expected a regular database file"));
    }
    let mode = if writable {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let path = &crate::amateras_constants::resolve_parent(path).map_err(fail)?;
    let db = Connection::open_with_flags(
        path,
        mode | OpenFlags::SQLITE_OPEN_NOFOLLOW | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sql)?;
    db.busy_timeout(timeout(seconds)?).map_err(sql)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;")
        .map_err(sql)?;
    Ok(db)
}
pub(crate) fn validate(db: &Connection) -> AdminResult<()> {
    let app: i64 = db
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(sql)?;
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(sql)?;
    if app != APP_ID || !(1..=3).contains(&version) {
        return Err(fail("unsupported Amateras session database"));
    }
    Ok(())
}

impl AdminFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            db_path: path.into(),
            read_only: true,
            host: None,
        }
    }
    pub fn with_host(mut self, host: Box<dyn AdminHost>) -> Self {
        self.host = Some(host);
        self
    }
    pub fn writable(path: impl Into<PathBuf>, host: Box<dyn AdminHost>) -> Self {
        Self {
            db_path: path.into(),
            read_only: false,
            host: Some(host),
        }
    }
    pub fn path(&self) -> &Path {
        &self.db_path
    }
    pub(crate) fn require_writable(&self, operation: &str) -> AdminResult<()> {
        if self.read_only {
            return Err(fail(format!("{operation} requires a writable store admin")));
        }
        Ok(())
    }
    pub(crate) fn host(&self) -> AdminResult<&dyn AdminHost> {
        self.host.as_deref().ok_or_else(|| {
            PersistenceError::CapabilityUnsupported("profile ownership unavailable".into())
        })
    }
    pub(crate) fn writer(&self, operation: &str) -> AdminResult<Connection> {
        self.require_writable(operation)?;
        let db = open(&self.db_path, true, 1.0)?;
        validate(&db)?;
        Ok(db)
    }
    pub(crate) fn reader(&self) -> AdminResult<Connection> {
        open(&self.db_path, false, 5.0)
    }
}
