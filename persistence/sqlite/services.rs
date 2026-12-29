use super::_state::{errors::classify_persistence_error, health};
use crate::persistence::core::{
    health::{StorageHealth, StorageProbe, StorageState},
    io_guard::check_storage_io,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub fn probe_state_db(path: &Path) -> StorageProbe {
    if check_storage_io("probe profile database").is_err() {
        return StorageProbe::degraded("storage_io_disabled");
    }
    match path.try_exists() {
        Ok(false) => return StorageProbe::not_initialized(),
        Err(_) => return StorageProbe::degraded("io_error"),
        Ok(true) => {}
    }
    if health::storage_state(path) == health::STORAGE_CORRUPT {
        return StorageProbe::corrupt();
    }
    let probe = || -> rusqlite::Result<()> {
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(Duration::from_secs(1))?;
        db.pragma_update(None, "query_only", true)?;
        db.query_row("SELECT name FROM sqlite_master LIMIT 1", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()?;
        Ok(())
    };
    match probe() {
        Ok(()) => StorageProbe::healthy(),
        Err(e) if health::note_storage_error(path, &e) => StorageProbe::corrupt(),
        Err(e) => StorageProbe::degraded(classify_persistence_error(&e)),
    }
}
pub struct SQLiteStorageHealth(pub PathBuf);
impl StorageHealth for SQLiteStorageHealth {
    fn storage_state(&self) -> StorageState {
        if health::storage_state(&self.0) == health::STORAGE_CORRUPT {
            StorageState::Corrupt
        } else {
            StorageState::Ok
        }
    }
    fn initialized(&self) -> bool {
        self.0.exists()
    }
    fn probe(&self) -> StorageProbe {
        probe_state_db(&self.0)
    }
}
