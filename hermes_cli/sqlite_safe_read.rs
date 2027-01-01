//! Coordinate raw SQLite file access with tracked handles.
//! Raw descriptors are never closed alongside a tracked live main database,
//! since that can release the process's POSIX advisory locks.
use crate::persistence::sqlite::_registry;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

type Counts = BTreeMap<PathBuf, usize>;
static LIVE: Mutex<Counts> = Mutex::new(BTreeMap::new());

fn key(path: &Path) -> PathBuf {
    path.canonicalize()
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_owned())
}

fn canonical_db_path(db: &Connection) -> rusqlite::Result<Option<PathBuf>> {
    let filename: String = db.query_row("PRAGMA database_list", [], |r| r.get(2))?;
    Ok((!filename.is_empty()).then(|| key(Path::new(&filename))))
}

fn live(counts: &Counts, path: &Path) -> bool {
    let path = key(path);
    let active = |p: &Path| {
        counts.contains_key(p) || !_registry::other_generations_for_path(p, None).is_empty()
    };
    if active(&path) {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        for suffix in ["-wal", "-shm", "-journal"] {
            if let Some(main) = name.strip_suffix(suffix) {
                if !main.is_empty() && active(&key(&path.with_file_name(main))) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn has_live_connection(path: &Path) -> bool {
    LIVE.lock().map_or(true, |counts| live(&counts, path))
}

/// Keep this guard alive until the external connection has actually closed.
#[must_use]
pub struct Registration(Option<PathBuf>);

pub fn track_connection(path: &Path) -> io::Result<Registration> {
    let mut counts = LIVE
        .lock()
        .map_err(|_| io::Error::other("tracking unavailable"))?;
    let name = key(path);
    *counts.entry(name.clone()).or_default() += 1;
    Ok(Registration(Some(name)))
}

impl Drop for Registration {
    fn drop(&mut self) {
        let Some(path) = self.0.take() else {
            return;
        };
        let Ok(mut counts) = LIVE.lock() else {
            return;
        };
        if let Some(count) = counts.get_mut(&path) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&path);
            }
        }
    }
}

pub fn untrack_connection(guard: Registration) {
    drop(guard);
}

/// Declaration order closes SQLite before releasing the registration.
pub struct TrackedConnection {
    db: Connection,
    _registration: Registration,
}

impl Deref for TrackedConnection {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.db
    }
}

impl TrackedConnection {
    pub(crate) fn destination(&mut self) -> &mut Connection {
        &mut self.db
    }
}

pub fn connect_tracked(path: &Path, flags: OpenFlags) -> rusqlite::Result<TrackedConnection> {
    connect_tracked_with(None, || Connection::open_with_flags(path, flags))
}

/// The opener must not recursively enter this tracker.
pub fn connect_tracked_with(
    tracking_path: Option<&Path>,
    open: impl FnOnce() -> rusqlite::Result<Connection>,
) -> rusqlite::Result<TrackedConnection> {
    let mut counts = LIVE.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let db = open()?;
    let resolved = match tracking_path {
        Some(path) => Some(key(path)),
        None => canonical_db_path(&db)?,
    };
    if let Some(path) = &resolved {
        *counts.entry(path.clone()).or_default() += 1;
    }
    Ok(TrackedConnection {
        db,
        _registration: Registration(resolved),
    })
}

pub fn page_count_bytes(db: &Connection) -> Option<u64> {
    let count: u64 = db.query_row("PRAGMA page_count", [], |r| r.get(0)).ok()?;
    let bytes: u64 = db.query_row("PRAGMA page_size", [], |r| r.get(0)).ok()?;
    count.checked_mul(bytes)
}

pub fn file_length_matches_header(db: &Connection) -> Option<bool> {
    let path = canonical_db_path(db).ok()??;
    let logical = page_count_bytes(db).filter(|n| *n > 0)?;
    Some(path.metadata().ok()?.len() >= logical)
}

/// Hold only for the raw file operation. Drop before opening another SQLite handle.
#[must_use]
pub struct OfflineGuard {
    _guard: MutexGuard<'static, Counts>,
}

pub fn offline_file_access(path: &Path) -> io::Result<OfflineGuard> {
    let guard = LIVE
        .lock()
        .map_err(|_| io::Error::other("tracking unavailable"))?;
    if live(&guard, path) {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "live SQLite connection prevents raw file access",
        ));
    }
    #[cfg(unix)]
    if let Ok(meta) = path.metadata() {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "ambiguous SQLite file alias",
            ));
        }
    }
    Ok(OfflineGuard { _guard: guard })
}

pub fn read_header_bytes_preopen(path: &Path, length: usize) -> Option<Vec<u8>> {
    let _guard = offline_file_access(path).ok()?;
    if !path.metadata().ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(length as u64)
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

crate::native::failure::named! {
    UntrackableConnectionError: ["RuntimeError", "Exception"],
    LiveConnectionError: ["RuntimeError", "Exception"],
}

crate::native::inputs::assign! {
    Kwargs {
        set_factory ["factory"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_and_sidecars_remain_protected_until_last_close() {
        let dir = std::env::temp_dir().join(format!("amateras-track-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("data.db");
        let db = connect_tracked(&path, OpenFlags::default()).unwrap();
        db.execute_batch("CREATE TABLE t(x)").unwrap();
        let second = connect_tracked(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(file_length_matches_header(&db), Some(true));
        assert!(has_live_connection(&dir.join("data.db-shm")));
        assert!(offline_file_access(&dir.join("data.db-wal")).is_err());
        drop(db);
        assert!(read_header_bytes_preopen(&path, 16).is_none());
        drop(second);
        assert_eq!(
            read_header_bytes_preopen(&path, 16).unwrap(),
            b"SQLite format 3\0"
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn memory_has_no_file() {
        let db = connect_tracked_with(None, Connection::open_in_memory).unwrap();
        assert_eq!(file_length_matches_header(&db), None);
    }
}
