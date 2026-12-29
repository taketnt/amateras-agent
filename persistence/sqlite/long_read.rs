//! Use a side reader only for the writer's verified WAL generation.
use super::_state::{
    common::stat_db_file_identity,
    readpool::{ReadKind, ReadPool},
};
use rusqlite::{Connection, Result};
use std::{path::Path, time::Duration};

pub fn side_reader<T>(
    path: &Path,
    writer_identity: Option<(u64, u64)>,
    application_id: i64,
    read: impl FnOnce(&Connection) -> Result<T>,
) -> Result<Option<T>> {
    if !super::_registry::wal_active_on(path, writer_identity, Some(application_id))
        || stat_db_file_identity(path) != writer_identity
        || crate::persistence::core::io_guard::check_storage_io("open long read").is_err()
    {
        return Ok(None);
    }
    let pool = ReadPool::new(path);
    let mut started = false;
    let outcome = pool.with_reader(ReadKind::Long, Duration::ZERO, |db| {
        let mode: String = db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        let app: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal")
            || app != application_id
            || !super::_registry::wal_active_on(path, writer_identity, Some(application_id))
            || stat_db_file_identity(path) != writer_identity
        {
            return Ok(None);
        }
        started = true;
        read(db).map(Some)
    });
    match outcome {
        Err(_) if !started => Ok(None),
        other => other,
    }
}
