//! Descriptor identity and WAL protection ranges. A SQLite read transaction
//! owns the snapshot for the duration of a callback. It is not an OFD lock.
use super::{common::stat_db_file_identity, holders::with_suffix};
use rusqlite::{Connection, Result, Transaction, TransactionBehavior};
use std::{collections::HashMap, fs, path::Path};
pub type Identity = (u64, u64);
pub type Held = HashMap<Identity, (u64, u64)>;

/// Rust 1.85 has no safe standard-library fcntl OFD interface.
pub fn supported() -> bool {
    false
}
pub fn own_descriptors() -> Option<Vec<(i32, Identity)>> {
    #[cfg(not(unix))]
    {
        return None;
    }
    #[cfg(unix)]
    for dir in ["/proc/self/fd", "/dev/fd"] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        return Some(
            entries
                .flatten()
                .filter_map(|ent| {
                    let fd = ent.file_name().to_str()?.parse::<i32>().ok()?;
                    Some((fd, stat_db_file_identity(&ent.path())?))
                })
                .collect(),
        );
    }
    #[cfg(unix)]
    None
}
pub fn guard_ranges(path: &Path) -> Held {
    let mut ranges = HashMap::new();
    for (name, range) in [
        (path.to_owned(), (0x40000002, 510)),
        (with_suffix(path, "-shm"), (128, 1)),
    ] {
        if let Some(id) = stat_db_file_identity(&name) {
            ranges.insert(id, range);
        }
    }
    ranges
}
pub fn hold(db: &mut Connection) -> Result<Transaction<'_>> {
    let guard = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    guard.query_row("SELECT count(*) FROM sqlite_master", [], |row| {
        row.get::<_, i64>(0)
    })?;
    Ok(guard)
}
pub fn release(guard: Transaction<'_>) -> Result<()> {
    guard.rollback()
}

pub const SHARED_SIZE: usize = 510;
