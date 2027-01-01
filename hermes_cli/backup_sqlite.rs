//! Consistent emergency snapshots using SQLite's online backup API.
use super::backup_integrity::{verify_offline, DEFAULT_INTEGRITY_CHECK_MAX_BYTES};
use super::sqlite_safe_read::{connect_tracked, offline_file_access};
use crate::utils::files::publish_new_file;
use rusqlite::{
    backup::{Backup, StepResult},
    Connection, ErrorCode, OpenFlags,
};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PREFIX: &str = "state.db.pre-update-emergency-";
const MAX_RESTARTS: usize = 20;
const FIRST_STEP_PAGES: i32 = 256;
const LOCK_HOLD_SECONDS: f64 = 0.25;
const ABANDONED_SECONDS: u64 = 7200;

#[derive(Default)]
struct Rate {
    pages: u64,
    seconds: f64,
    total: i32,
}

impl Rate {
    fn per_second(&self) -> f64 {
        self.pages as f64 / self.seconds.max(1e-6)
    }
}

fn sql(e: rusqlite::Error) -> io::Error {
    io::Error::other(e)
}

fn attempt(
    src: &Connection,
    dst: &mut Connection,
    pages: i32,
    timeout: Duration,
    sleep: Duration,
    rate: &mut Rate,
) -> io::Result<bool> {
    let backup = Backup::new(src, dst).map_err(sql)?;
    let mut progress = Instant::now();
    let mut previous = None;
    loop {
        let start = Instant::now();
        let step = match backup.step(pages) {
            Ok(step) => step,
            Err(e)
                if matches!(
                    e.sqlite_error_code(),
                    Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                ) =>
            {
                StepResult::Busy
            }
            Err(e) => return Err(sql(e)),
        };
        match step {
            StepResult::Busy | StepResult::Locked => {
                let left = timeout.saturating_sub(progress.elapsed());
                if left.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "SQLite backup busy",
                    ));
                }
                thread::sleep(sleep.min(left));
            }
            StepResult::Done => return Ok(true),
            StepResult::More => {
                let p = backup.progress();
                let restarted = previous.is_some_and(|n| p.remaining >= n);
                let from = if restarted {
                    p.pagecount
                } else {
                    previous.unwrap_or(p.pagecount)
                };
                rate.pages += from.saturating_sub(p.remaining).max(0) as u64;
                rate.seconds += start.elapsed().as_secs_f64();
                rate.total = p.pagecount;
                if restarted {
                    return Ok(false);
                }
                previous = Some(p.remaining);
                progress = Instant::now();
            }
            _ => return Err(io::Error::other("unknown SQLite backup state")),
        }
    }
}

fn copy_pages(src: &Connection, dst: &mut Connection, timeout: Duration) -> io::Result<()> {
    // Ask SQLite directly, never close a raw descriptor on a live source.
    let journal: String = src
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .map_err(sql)?;
    let mut rate = Rate::default();
    let wal = journal.eq_ignore_ascii_case("wal");
    let pause = Duration::from_millis(if wal { 100 } else { 10 });
    if !wal {
        let mut pages = FIRST_STEP_PAGES;
        for _ in 0..=MAX_RESTARTS {
            if attempt(src, dst, pages, timeout, pause, &mut rate)? {
                return Ok(());
            }
            pages = FIRST_STEP_PAGES.max((rate.per_second() * 0.1) as i32);
        }
        if rate.total as f64 / rate.per_second().max(1.0) > LOCK_HOLD_SECONDS {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "continuous writes would require a long exclusive snapshot",
            ));
        }
    }
    if !attempt(src, dst, -1, timeout, pause, &mut rate)? {
        return Err(io::Error::other("snapshot restarted"));
    }
    Ok(())
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

const SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

struct Stage(PathBuf, bool);

impl Stage {
    fn create(path: &Path) -> io::Result<Self> {
        let _guard = offline_file_access(path)?;
        for suffix in SUFFIXES {
            let file = sidecar(path, suffix);
            if file.try_exists()? || file.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "stale sidecar",
                ));
            }
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?;
        Ok(Self(path.to_owned(), true))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.1 {
            return;
        }
        if let Ok(_guard) = offline_file_access(&self.0) {
            for suffix in SUFFIXES {
                let _ = fs::remove_file(sidecar(&self.0, suffix));
            }
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn snapshot(source: &Path, staging: &Path, timeout: Duration) -> io::Result<Stage> {
    if !source.symlink_metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid database source",
        ));
    }
    let stage = Stage::create(staging)?;
    thread::scope(|scope| {
        thread::Builder::new()
            .name("sqlite-snapshot".into())
            .spawn_scoped(scope, || {
                let src = connect_tracked(source, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sql)?;
                src.busy_timeout(Duration::ZERO).map_err(sql)?;
                let mut dst =
                    connect_tracked(staging, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(sql)?;
                dst.busy_timeout(Duration::ZERO).map_err(sql)?;
                copy_pages(&src, dst.destination(), timeout)?;
                // A read-only open of a WAL database without its -shm file can fail.
                dst.destination()
                    .query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(()))
                    .map_err(sql)
            })?
            .join()
            .map_err(|_| io::Error::other("snapshot worker failed"))?
    })?;
    Ok(stage)
}

/// A fresh, exclusive destination is required. Existing files are never truncated.
pub fn safe_copy_db(source: &Path, destination: &Path, timeout: Duration) -> bool {
    let Ok(mut stage) = snapshot(source, destination, timeout) else {
        return false;
    };
    // Transfer ownership of the completed database to the caller.
    stage.1 = false;
    true
}

fn emergency_files(home: &Path, staged: bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(home) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?.strip_prefix(PREFIX)?;
            let is_match = if staged {
                name.ends_with(".partial")
                    || SUFFIXES
                        .iter()
                        .any(|s| name.ends_with(&format!(".partial{s}")))
            } else {
                name.ends_with(".bak")
            };
            (is_match && entry.file_type().ok()?.is_file()).then(|| entry.path())
        })
        .collect()
}

pub fn reclaim_abandoned_staging(home: &Path, now: SystemTime) {
    for file in emergency_files(home, true) {
        let old = file
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > Duration::from_secs(ABANDONED_SECONDS));
        if old {
            if let Ok(_guard) = offline_file_access(&file) {
                let _ = fs::remove_file(file);
            }
        }
    }
}

fn verify(path: &Path) -> io::Result<u64> {
    let size = path.metadata()?.len();
    let verdict = verify_offline(path, false, DEFAULT_INTEGRITY_CHECK_MAX_BYTES);
    if verdict["valid"] != true {
        return Err(io::Error::other(
            "snapshot header or schema verification failed",
        ));
    }
    if size <= DEFAULT_INTEGRITY_CHECK_MAX_BYTES {
        let db = connect_tracked(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sql)?;
        let mut query = db.prepare("PRAGMA quick_check").map_err(sql)?;
        let mut rows = query.query([]).map_err(sql)?;
        let first = rows
            .next()
            .map_err(sql)?
            .map(|r| r.get::<_, String>(0))
            .transpose()
            .map_err(sql)?;
        if first.as_deref() != Some("ok") || rows.next().map_err(sql)?.is_some() {
            return Err(io::Error::other("snapshot quick_check failed"));
        }
    }
    Ok(size)
}

pub fn preflight_state_db(home: &Path) -> io::Result<Value> {
    let source = home.join("state.db");
    if !source.try_exists()? {
        return Ok(json!({"path":null,"message":"state.db not found (fresh install?)"}));
    }
    let now = SystemTime::now();
    reclaim_abandoned_staging(home, now);
    let t = now.duration_since(UNIX_EPOCH).map_err(io::Error::other)?;
    let iso = crate::cron::jobs_time::utc_iso(t.as_secs() as f64);
    let date = iso
        .strip_suffix("+00:00")
        .ok_or_else(|| io::Error::other("invalid time"))?;
    let stamp = format!("{}-{:06}Z", date.replace(':', "-"), t.subsec_micros());
    let base = format!("{PREFIX}{stamp}-{}", std::process::id());
    let path = home.join(format!("{base}.bak"));
    let staging = home.join(format!("{base}.partial"));
    let stage = snapshot(&source, &staging, Duration::from_secs(10))?;
    let bytes = verify(&stage.0)?;
    {
        let _guard = offline_file_access(&stage.0)?;
        OpenOptions::new().write(true).open(&stage.0)?.sync_all()?;
        if !publish_new_file(&stage.0, &path)? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "snapshot exists",
            ));
        }
    }
    drop(stage);
    let mut files = emergency_files(home, false);
    files.sort();
    for old in files.iter().rev().skip(2) {
        if old != &path {
            if let Ok(_guard) = offline_file_access(old) {
                let _ = fs::remove_file(old);
            }
        }
    }
    Ok(json!({"path":path,"bytes":bytes}))
}

pub const ROLLBACK_STEP_SECONDS: f64 = 0.1;
pub const ROLLBACK_BUSY_SLEEP_SECONDS: f64 = 0.01;
pub const ROLLBACK_MAX_RESTARTS: usize = 20;
pub const ROLLBACK_LOCK_HOLD_SECONDS: f64 = 0.25;
pub const ABANDONED_STAGING_SECONDS: usize = 2 * 3600;
pub const QUICK_CHECK_MAX_BYTES: usize = 2 << 30;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_live_wal_and_keep_two_generations() {
        let home = std::env::temp_dir().join(format!("amateras-snap-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        assert!(preflight_state_db(&home).unwrap()["path"].is_null());
        let src = home.join("state.db");
        let writer = connect_tracked(&src, OpenFlags::default()).unwrap();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE sample(n);")
            .unwrap();
        for n in 1..=3 {
            writer
                .execute("INSERT INTO sample VALUES (?)", [n])
                .unwrap();
            let result = preflight_state_db(&home).unwrap();
            let path = Path::new(result["path"].as_str().unwrap());
            let db = connect_tracked(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            let count: i32 = db
                .query_row("SELECT count(*) FROM sample", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, n);
        }
        assert_eq!(emergency_files(&home, false).len(), 2);
        assert!(emergency_files(&home, true).is_empty());
        drop(writer);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn copy_failure_preserves_existing_files() {
        let home = std::env::temp_dir().join(format!("amateras-copy-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let source = home.join("source");
        let target = home.join("target");
        fs::write(&source, b"invalid").unwrap();
        assert!(!safe_copy_db(&source, &target, Duration::ZERO));
        assert!(!target.exists());
        fs::write(&target, b"previous").unwrap();
        assert!(!safe_copy_db(&source, &target, Duration::ZERO));
        assert_eq!(fs::read(&target).unwrap(), b"previous");
        fs::remove_dir_all(home).unwrap();
    }
}
