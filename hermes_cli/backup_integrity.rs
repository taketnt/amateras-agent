//! Read-only verification of offline SQLite snapshots.
use super::sqlite_safe_read::{connect_tracked, offline_file_access};
use crate::persistence::sqlite::{_registry, admin::_backup};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    time::Duration,
};

pub const DEFAULT_INTEGRITY_CHECK_MAX_BYTES: u64 = 2 << 30;
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

fn store_name(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|v| v.to_str()),
        Some("state.db" | "shared-state.db")
    )
}

fn query_ro<T>(
    path: &Path,
    query: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    let db = connect_tracked(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(1))?;
    query(&db)
}

fn done(valid: bool, message: impl Into<String>, size: Option<u64>) -> Value {
    json!({"valid":valid, "message":message.into(), "size":size})
}

fn grouped(bytes: u64) -> String {
    let mut digits = bytes.to_string();
    let mut n = digits.len();
    while n > 3 {
        n -= 3;
        digits.insert(n, ',');
    }
    digits
}

/// The caller must ensure that an offline snapshot stays offline throughout verification.
/// Acquire the host's tracked pre-open guard before opening a raw file descriptor. Closing
/// one beside an active SQLite handle can release the process's POSIX locks.
#[allow(clippy::format_collect)]
pub fn verify_sqlite_integrity<G>(
    path: &Path,
    check_header: bool,
    run_pragma: bool,
    max_bytes: u64,
    preopen_guard: impl FnOnce(&Path) -> io::Result<G>,
) -> Value {
    if store_name(path) || path.canonicalize().is_ok_and(|p| store_name(&p)) {
        return match _backup::verify_sqlite_integrity(path, max_bytes) {
            Ok(facts) => Value::Object(facts),
            Err(_) => done(false, "storage integrity probe unavailable", None),
        };
    }
    let size = match path.metadata() {
        Ok(meta) if meta.is_file() => meta.len(),
        Ok(_) => return done(false, "not a regular database", None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return done(false, format!("not found: {}", path.display()), None);
        }
        Err(e) => return done(false, format!("cannot stat: {e}"), None),
    };
    let fail = |msg: String| done(false, msg, Some(size));
    if size < 100 {
        return fail(format!(
            "too small ({size} bytes) to be a valid SQLite database"
        ));
    }
    if check_header {
        if !_registry::other_generations_for_path(path, None).is_empty() {
            return fail("cannot read header".into());
        }
        let Ok(_guard) = preopen_guard(path) else {
            return fail("cannot read header".into());
        };
        let mut header = [0; 16];
        if fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut header))
            .is_err()
        {
            return fail("cannot read header".into());
        }
        if &header != SQLITE_HEADER {
            let hex: String = header.iter().map(|b| format!("{b:02x}")).collect();
            return fail(format!("missing SQLite header magic (got '{hex}')"));
        }
    }
    if max_bytes > 0 && size > max_bytes {
        let probe = query_ro(path, |db| {
            db.query_row("PRAGMA schema_version", [], |r| r.get::<_, i64>(0))?;
            db.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
        });
        if let Err(e) = probe {
            return fail(format!("schema probe failed: {e}"));
        }
        let message = format!(
            "size {} bytes exceeds max_bytes {}; skipped PRAGMA integrity_check (header + schema probe passed)",
            grouped(size), grouped(max_bytes)
        );
        return done(true, message, Some(size));
    }
    if !run_pragma {
        return done(true, "header check passed", Some(size));
    }
    let rows = query_ro(path, |db| {
        let mut stmt = db.prepare("PRAGMA integrity_check")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.take(5).collect::<rusqlite::Result<Vec<_>>>()
    });
    match rows {
        Ok(rows) if rows.len() == 1 && rows[0] == "ok" => {
            done(true, "integrity check passed", Some(size))
        }
        Ok(rows) => fail(format!("integrity check failed: {}", rows.join("; "))),
        Err(e) => fail(format!("cannot open database: {e}")),
    }
}

/// Standard verifier for a staged, offline snapshot.
pub fn verify_offline(path: &Path, run_pragma: bool, max_bytes: u64) -> Value {
    verify_sqlite_integrity(path, true, run_pragma, max_bytes, offline_file_access)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_snapshot_and_size_boundary() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("amateras-probe-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("snapshot.db");
        let check = |limit| verify_sqlite_integrity(&path, true, true, limit, |_| Ok(()));
        assert_eq!(check(0)["valid"], false);
        assert!(!path.exists());
        fs::write(&path, [0; 99])?;
        assert_eq!(check(0)["size"], 99);
        fs::write(&path, [0; 100])?;
        assert_eq!(check(0)["valid"], false);
        fs::remove_file(&path)?;
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE sample(x)")
            .unwrap();
        let size = path.metadata()?.len();
        assert_eq!(check(size)["message"], "integrity check passed");
        assert!(check(size - 1)["message"]
            .as_str()
            .unwrap()
            .contains("schema probe passed"));
        assert_eq!(
            verify_sqlite_integrity(&path, true, true, 0, |_| {
                Err::<(), _>(io::Error::other("busy"))
            })["valid"],
            false
        );
        fs::remove_dir_all(dir)
    }

    #[test]
    fn storage_admin_always_verifies_store_files() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("amateras-store-probe-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("shared-state.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE sample(x)")
            .unwrap();
        let result = verify_sqlite_integrity::<()>(&path, false, false, 0, |_| panic!());
        assert_eq!(result["valid"], true);
        fs::remove_dir_all(dir)
    }
}
