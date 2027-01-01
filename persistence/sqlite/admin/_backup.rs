//! Online snapshots and controlled restore using SQLite's page-copy API.
use super::_base::{facts, fail, io_error, open, sidecar, sql, timeout, validate, AdminFile};
use crate::{
    persistence::core::{
        admin::{AdminResult, Facts, BACKUP_TIMEOUT_S},
        errors::PersistenceError,
    },
    session_rules::state_compat::{FEATURE_MARKER_PREFIX, WRITER_KEY},
};
use rusqlite::{
    backup::{Backup, StepResult},
    Connection, OptionalExtension,
};
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn stamp() -> AdminResult<u128> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| fail("invalid system clock"))?
        .as_nanos())
}
fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub(crate) struct Staged(pub PathBuf);
impl Staged {
    pub(crate) fn new(home: &Path) -> AdminResult<Self> {
        let dir = home.join(format!(
            ".amateras-stage-{}-{}",
            std::process::id(),
            stamp()?
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).map_err(io_error)?;
        let stage = Self(dir.join("state.db"));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(&stage.0).map_err(io_error)?;
        Ok(stage)
    }
}
impl Drop for Staged {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = fs::remove_file(sidecar(&self.0, suffix));
        }
        if let Some(p) = self.0.parent() {
            let _ = fs::remove_dir(p);
        }
    }
}

pub(crate) fn copy_pages(src: &Connection, dst: &mut Connection, seconds: f64) -> AdminResult<()> {
    let deadline = Instant::now() + timeout(seconds)?;
    let backup = Backup::new(src, dst).map_err(sql)?;
    loop {
        if Instant::now() >= deadline {
            return Err(PersistenceError::contention(
                "SQLite backup deadline exceeded",
            ));
        }
        match backup.step(128).map_err(sql)? {
            StepResult::Done => return Ok(()),
            StepResult::More => {}
            StepResult::Busy | StepResult::Locked => std::thread::sleep(Duration::from_millis(10)),
            _ => return Err(fail("unknown SQLite backup state")),
        }
    }
}
fn exists(db: &Connection, name: &str) -> AdminResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [name],
        |r| r.get(0),
    )
    .map_err(sql)
}
fn epoch(db: &Connection) -> AdminResult<u64> {
    if !exists(db, "runtime_epoch")? {
        return Ok(0);
    }
    Ok(db
        .query_row(
            "SELECT epoch FROM runtime_epoch WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?
        .unwrap_or(0))
}
fn checked_copy(src: &Connection, path: &Path, seconds: f64) -> AdminResult<()> {
    let mut dest = open(path, true, 0.1)?;
    copy_pages(src, &mut dest, seconds)?;
    let mode: String = dest
        .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
        .map_err(sql)?;
    if mode != "delete" {
        return Err(fail("snapshot is not self-contained"));
    }
    let quick: String = dest
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(sql)?;
    if quick != "ok" {
        return Err(PersistenceError::CorruptStoreError(quick));
    }
    dest.close().map_err(|(_, e)| sql(e))?;
    fs::File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(io_error)
}

pub fn verify_sqlite_integrity(path: &Path, max_bytes: u64) -> AdminResult<Facts> {
    let size = match path.symlink_metadata() {
        Ok(st) if st.is_file() => st.len(),
        Ok(_) => {
            return Ok(facts(
                json!({"valid":false,"message":"not a regular database","size":null}),
            ))
        }
        Err(e) => {
            return Ok(facts(
                json!({"valid":false,"message":e.to_string(),"size":null}),
            ))
        }
    };
    let probe = || -> AdminResult<(bool, String)> {
        let db = open(path, false, 1.0)?;
        let pages: u64 = db
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .map_err(sql)?;
        let bytes: u64 = db
            .query_row("PRAGMA page_size", [], |r| r.get(0))
            .map_err(sql)?;
        if pages == 0 {
            return Ok((false, "empty SQLite database".into()));
        }
        db.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(sql)?;
        if max_bytes > 0 && size.max(pages.saturating_mul(bytes)) > max_bytes {
            return Ok((
                true,
                "schema probe passed, full integrity check skipped due to size".into(),
            ));
        }
        let finding: String = db
            .query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))
            .map_err(sql)?;
        Ok((finding == "ok", finding))
    };
    let (valid, msg) = match probe() {
        Ok((ok, msg)) => (Some(ok), msg),
        Err(PersistenceError::CorruptStoreError(s)) => (Some(false), s),
        Err(_) => (None, "integrity probe unavailable".into()),
    };
    Ok(facts(json!({"valid":valid,"message":msg,"size":size})))
}

impl AdminFile {
    pub fn backup_to(&self, dst: &Path, seconds: f64) -> AdminResult<bool> {
        if dst.try_exists().map_err(io_error)? {
            return Err(fail("snapshot destination already exists"));
        }
        let src = self.reader()?;
        src.busy_timeout(Duration::from_millis(50)).map_err(sql)?;
        let staged = Staged::new(parent(dst))?;
        checked_copy(&src, &staged.0, seconds)?;
        fs::hard_link(&staged.0, dst).map_err(io_error)?;
        Ok(true)
    }

    pub fn preflight_backup(&self) -> AdminResult<Facts> {
        if !self.db_path.try_exists().map_err(io_error)? {
            return Ok(facts(json!({"path":null,"message":"state.db not found"})));
        }
        let home = parent(&self.db_path);
        let name = self
            .db_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| fail("invalid file name"))?;
        let prefix = format!("{name}.pre-update-emergency-");
        let dst = home.join(format!(
            "{prefix}{:020}-{}.bak",
            stamp()?,
            std::process::id()
        ));
        self.backup_to(&dst, BACKUP_TIMEOUT_S)?;
        let size = fs::metadata(&dst).map_err(io_error)?.len();
        let mut backups = Vec::new();
        for entry in fs::read_dir(home).map_err(io_error)?.flatten() {
            let file = entry.file_name();
            let Some(tag) = file
                .to_str()
                .and_then(|s| s.strip_prefix(&prefix))
                .and_then(|s| s.strip_suffix(".bak"))
            else {
                continue;
            };
            let Some((ts, pid)) = tag.split_once('-') else {
                continue;
            };
            if ts.len() == 20
                && ts.parse::<u128>().is_ok()
                && pid.parse::<u32>().is_ok()
                && entry.file_type().is_ok_and(|t| t.is_file())
            {
                backups.push(entry.path());
            }
        }
        backups.sort();
        for old in backups.into_iter().rev().skip(2) {
            if old != dst {
                let _ = fs::remove_file(old);
            }
        }
        Ok(facts(json!({"path":dst,"bytes":size})))
    }

    pub fn verify_file(path: &Path, max_bytes: u64) -> AdminResult<Facts> {
        verify_sqlite_integrity(path, max_bytes)
    }

    pub fn restore_epoch_floor(&self) -> io::Result<u64> {
        if !self.db_path.try_exists()? {
            return Ok(0);
        }
        self.reader()
            .and_then(|db| epoch(&db))
            .map_err(|_| io::Error::other("cannot read runtime epoch"))
    }

    pub fn restore_from(
        &mut self,
        snapshot: &Path,
        before_publish: Option<&mut dyn FnMut() -> AdminResult<()>>,
    ) -> AdminResult<bool> {
        self.require_writable("restore")?;
        let _lease = self.host()?.exclusive(&self.db_path)?;
        if !self.host()?.holders(&self.db_path)?.is_empty() {
            return Err(PersistenceError::contention("live database holders"));
        }
        let staged = Staged::new(parent(&self.db_path))?;
        {
            let source = open(snapshot, false, 1.0)?;
            validate(&source)?;
            checked_copy(&source, &staged.0, BACKUP_TIMEOUT_S)?;
        }
        let prepared = open(&staged.0, true, 1.0)?;
        validate(&prepared)?;
        let floor = self.restore_epoch_floor().map_err(io_error)?;
        let high = floor.max(epoch(&prepared)?);
        if high > 0 {
            if high >= i64::MAX as u64 {
                return Err(fail("runtime epoch exhausted"));
            }
            prepared.execute_batch("CREATE TABLE IF NOT EXISTS runtime_epoch(singleton INTEGER PRIMARY KEY CHECK(singleton=1),epoch INTEGER NOT NULL,instance_id TEXT NOT NULL);").map_err(sql)?;
            prepared.execute("INSERT INTO runtime_epoch(singleton,epoch,instance_id) VALUES(1,?1,'offline-restore')
                ON CONFLICT(singleton) DO UPDATE SET epoch=excluded.epoch,instance_id=excluded.instance_id",[high]).map_err(sql)?;
        }
        if !self.db_path.try_exists().map_err(io_error)? {
            for suffix in ["-wal", "-journal", "-shm"] {
                if sidecar(&self.db_path, suffix)
                    .try_exists()
                    .map_err(io_error)?
                {
                    return Err(fail("orphan SQLite sidecar"));
                }
            }
            drop(prepared);
            if let Some(f) = before_publish {
                f()?;
            }
            fs::hard_link(&staged.0, &self.db_path).map_err(io_error)?;
        } else {
            let mut dst = self.writer("restore")?;
            if epoch(&dst)? != floor {
                return Err(PersistenceError::contention("runtime epoch changed"));
            }
            if let Some(f) = before_publish {
                f()?;
            }
            copy_pages(&prepared, &mut dst, BACKUP_TIMEOUT_S)?;
        }
        Ok(true)
    }

    pub fn session_row_counts(&self) -> AdminResult<Option<(u64, u64)>> {
        if !self.db_path.is_file() {
            return Ok(None);
        }
        let db = self.reader()?;
        db.query_row(
            "SELECT (SELECT count(*) FROM sessions),(SELECT count(*) FROM messages)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(sql)
    }

    pub fn has_runtime_ledger_table(path: &Path) -> AdminResult<bool> {
        exists(&open(path, false, 5.0)?, "session_admissions")
    }
    pub fn has_runtime_ledger_rows(path: &Path) -> AdminResult<bool> {
        if !path.is_file() {
            return Ok(false);
        }
        let db = open(path, false, 5.0)?;
        for table in ["session_admissions", "worker_executions"] {
            if exists(&db, table)?
                && db
                    .query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table})"), [], |r| {
                        r.get::<_, bool>(0)
                    })
                    .map_err(sql)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn table_names_of(path: &Path, seconds: f64) -> AdminResult<BTreeSet<String>> {
        let db = open(path, false, seconds)?;
        let mut q = db
            .prepare("SELECT name FROM sqlite_master WHERE type='table'")
            .map_err(sql)?;
        let rows = q.query_map([], |r| r.get(0)).map_err(sql)?;
        rows.collect::<rusqlite::Result<_>>().map_err(sql)
    }
    pub fn schema_version_of(path: &Path, seconds: f64) -> AdminResult<Option<i64>> {
        let db = open(path, false, seconds)?;
        let query = if exists(&db, "schema_version")? {
            "SELECT version FROM schema_version LIMIT 1"
        } else {
            "PRAGMA user_version"
        };
        db.query_row(query, [], |r| r.get(0))
            .optional()
            .map_err(sql)
    }
    pub fn state_compat_facts(path: &Path, seconds: f64) -> AdminResult<Facts> {
        let mut db = open(path, false, seconds)?;
        let tx = db.transaction().map_err(sql)?;
        let schema: i64 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(sql)?;
        let mut out = facts(json!({"schema_version":schema,"writer":null,"features":[]}));
        if exists(&tx, "state_meta")? {
            let raw = tx
                .query_row(
                    "SELECT value FROM state_meta WHERE key=?1",
                    [WRITER_KEY],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(sql)?;
            if let Some(raw) = raw {
                out.insert(
                    "writer".into(),
                    serde_json::from_str(&raw).map_err(|_| fail("invalid writer record"))?,
                );
            }
            let mut q = tx
                .prepare("SELECT key FROM state_meta WHERE key GLOB ?1 ORDER BY key")
                .map_err(sql)?;
            let rows = q
                .query_map([format!("{FEATURE_MARKER_PREFIX}*")], |r| {
                    r.get::<_, String>(0)
                })
                .map_err(sql)?;
            let keys = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(sql)?;
            out.insert("features".into(), json!(keys));
        }
        Ok(out)
    }
}

pub const DEFAULT_INTEGRITY_CHECK_MAX_BYTES: usize = 2 << 30;
pub const ROLLBACK_STEP_SECONDS: f64 = 0.1;
pub const ROLLBACK_BUSY_SLEEP_SECONDS: f64 = 0.01;
pub const ROLLBACK_MAX_RESTARTS: usize = 20;
pub const ROLLBACK_LOCK_HOLD_SECONDS: f64 = 0.25;
pub const ABANDONED_STAGING_SECONDS: usize = 2 * 3600;

crate::native::inputs::required! {
    SourceCheck {
        message,
        valid,
    }
    Staged {
        message,
        valid,
    }
    Verdict {
        message,
        valid,
    }
}
