//! Offline, bounded SQLite index repair. No edits to sqlite_master and no
//! promotion of a partial image. Validate the same strategy on a scratch
//! database before attempting it in a rollback-capable live transaction.
use super::{
    common::{canonical, fts_rebuild_admission, stat_db_file_identity},
    dbfile::{self, copy_snapshot_file, new_file, private_directory, stamp},
    guard::check_test_isolation,
    holders::{sqlite_family, with_suffix},
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};

const SAMPLE: usize = 65536;
pub const MAX_PERSISTENT_REPAIR_ATTEMPTS: u64 = 3;
pub const FTS_TABLES: [&str; 2] = ["messages_fts", "messages_fts_trigram"];
static ATTEMPTS: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);
type RepairResult<T> = Result<T, Box<dyn std::error::Error>>;

pub fn claim_repair_attempt(path: &Path) -> bool {
    let key = canonical(path);
    ATTEMPTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key)
}
pub fn sidecars(path: &Path) -> [PathBuf; 3] {
    ["-wal", "-shm", "-journal"].map(|s| with_suffix(path, s))
}
pub fn mask_volatile_header(bytes: &mut [u8]) {
    for offset in [24, 92] {
        if let Some(range) = bytes.get_mut(offset..offset + 4) {
            range.fill(0)
        }
    }
}
pub fn db_fingerprint(path: &Path) -> io::Result<String> {
    if !super::holders::in_process_state_db_holders(path).is_empty() {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    dbfile::refuse_planted_state_db_link(path)?;
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = vec![0; len.min(SAMPLE as u64) as usize];
    f.read_exact(&mut head)?;
    mask_volatile_header(&mut head);
    let mut hash = Sha256::new();
    hash.update(&head);
    if len > SAMPLE as u64 {
        f.seek(SeekFrom::End(-(SAMPLE as i64)))?;
        f.read_exact(&mut head)?;
        hash.update(&head);
    }
    Ok(format!("{len}:{}", &format!("{:x}", hash.finalize())[..32]))
}
pub fn repair_backup_headroom_bytes(total: u64) -> u64 {
    (total / 50).max(256 * 1024 * 1024)
}
fn image_size(path: &Path) -> io::Result<u64> {
    let mut total = path.metadata()?.len();
    for p in sidecars(path) {
        if p.try_exists()? {
            total = total.saturating_add(p.metadata()?.len());
        }
    }
    Ok(total)
}
pub fn repair_snapshot_timeout_seconds(path: &Path) -> io::Result<f64> {
    Ok((image_size(path)? as f64 / (10.0 * 1024.0 * 1024.0)).max(120.0))
}
pub fn repair_scratch_space_error(
    bytes: u64,
    free: u64,
    total: u64,
    backup: bool,
) -> Option<String> {
    let required = bytes
        .saturating_mul(if backup { 4 } else { 3 })
        .saturating_add(repair_backup_headroom_bytes(total));
    (free < required)
        .then(|| format!("Insufficient space for repair. Need {required} bytes, {free} available"))
}
fn check_budget(path: &Path, backup: bool) -> RepairResult<()> {
    let out = std::process::Command::new("/bin/df")
        .arg("-Pk")
        .arg(path)
        .env("LC_ALL", "C")
        .output()?;
    if !out.status.success() {
        return Err("Cannot determine storage capacity".into());
    }
    let text = std::str::from_utf8(&out.stdout)?;
    let mut fields = text
        .lines()
        .nth(1)
        .ok_or("Missing disk usage report")?
        .split_whitespace();
    let total = fields
        .nth(1)
        .ok_or("Missing storage capacity")?
        .parse::<u64>()?
        .checked_mul(1024)
        .ok_or("Storage capacity overflow")?;
    let free = fields
        .nth(1)
        .ok_or("Missing available capacity")?
        .parse::<u64>()?
        .checked_mul(1024)
        .ok_or("Free space overflow")?;
    if let Some(err) = repair_scratch_space_error(image_size(path)?, free, total, backup) {
        return Err(err.into());
    }
    Ok(())
}
pub fn preflight_db_writability(path: &Path, directory_only: bool) -> io::Result<()> {
    if path == Path::new(":memory:") || path.to_string_lossy().starts_with("file:") {
        return Ok(());
    }
    check_test_isolation(path)?;
    let dir = canonical(path)
        .parent()
        .ok_or(io::ErrorKind::InvalidInput)?
        .to_owned();
    if dir.metadata()?.permissions().readonly() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if !directory_only {
        for file in sqlite_family(path) {
            if file.try_exists()? {
                let st = file.symlink_metadata()?;
                if !st.is_file() || st.permissions().readonly() {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
            }
        }
    }
    Ok(())
}
pub fn repair_ledger_path(path: &Path) -> PathBuf {
    with_suffix(path, ".repair-attempts.json")
}
fn read_ledger(path: &Path) -> io::Result<Value> {
    let file = repair_ledger_path(path);
    if !file.try_exists()? {
        return Ok(Value::Null);
    }
    let st = file.symlink_metadata()?;
    if !st.is_file() || st.len() > 65536 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    serde_json::from_reader(File::open(file)?).map_err(io::Error::other)
}
pub fn persistent_repair_attempts_exhausted(path: &Path, fingerprint: &str) -> io::Result<bool> {
    let v = read_ledger(path)?;
    Ok(v["fingerprint"] == fingerprint
        && v["failed_attempts"].as_u64().unwrap_or(0) >= MAX_PERSISTENT_REPAIR_ATTEMPTS)
}
fn record_outcome(path: &Path, fp: &str, repaired: bool) -> io::Result<()> {
    let ledger = repair_ledger_path(path);
    if repaired {
        if ledger.try_exists()? {
            fs::remove_file(ledger)?;
        }
        return Ok(());
    }
    let old = read_ledger(path)?;
    let count = if old["fingerprint"] == fp {
        old["failed_attempts"]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(1)
    } else {
        1
    };
    let tmp = with_suffix(&ledger, &format!(".{}.tmp", stamp()));
    let mut f = new_file(&tmp)?;
    let body = json!({"fingerprint":fp,"failed_attempts":count,"last_attempt":(stamp()/1_000_000_000) as u64});
    f.write_all(body.to_string().as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, ledger)
}
fn fts_object(name: &str) -> bool {
    ["messages_fts", "messages_fts_trigram", "messages_fts_cjk"]
        .iter()
        .any(|prefix| {
            matches!(
                name.strip_prefix(*prefix),
                Some(
                    "" | "_data"
                        | "_idx"
                        | "_content"
                        | "_docsize"
                        | "_config"
                        | "_segdir"
                        | "_segments"
                )
            )
        })
}
pub fn integrity_damage_is_structural(lines: &[String], master: &[(i64, String, String)]) -> bool {
    for line in lines {
        if line.starts_with("Freelist") {
            return true;
        }
        if let Some((_, tail)) = line.split_once("Tree ") {
            if let Some(page) = tail
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|s| s.parse::<i64>().ok())
            {
                if page > 0
                    && master
                        .iter()
                        .any(|(rp, _, name)| *rp == page && !name.is_empty() && !fts_object(name))
                {
                    return true;
                }
            }
        }
        if let Some((_, tail)) = line.split_once("missing from index ") {
            if tail
                .split_whitespace()
                .next()
                .is_some_and(|n| !fts_object(n))
            {
                return true;
            }
        }
    }
    false
}
fn integrity(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut q = db.prepare("PRAGMA integrity_check")?;
    let rows = q
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if rows.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(rows
        .into_iter()
        .filter(|s| !s.eq_ignore_ascii_case("ok"))
        .collect())
}
pub fn state_db_has_structural_damage(path: &Path) -> RepairResult<bool> {
    check_test_isolation(path)?;
    dbfile::refuse_planted_state_db_link(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let lines = integrity(&db)?;
    let mut q = db.prepare("SELECT rootpage,type,name FROM sqlite_master")?;
    let rows = q
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(integrity_damage_is_structural(&lines, &rows))
}
fn verify(db: &Connection) -> RepairResult<()> {
    let problems = integrity(db)?;
    if !problems.is_empty() {
        return Err(problems
            .into_iter()
            .take(3)
            .collect::<Vec<_>>()
            .join("; ")
            .into());
    }
    db.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))?;
    for table in FTS_TABLES {
        if is_fts(db, table)? {
            let sql = format!("SELECT count(*) FROM {table} WHERE {table} MATCH '\"\"'");
            db.query_row(&sql, [], |r| r.get::<_, i64>(0))?;
        }
    }
    Ok(())
}
fn is_fts(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=? AND lower(sql) LIKE '%using fts5%')",[name],|r|r.get(0))
}
fn apply(db: &mut Connection, strategy: &str) -> RepairResult<()> {
    db.busy_timeout(Duration::ZERO)?;
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA trusted_schema=OFF;")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Exclusive)?;
    let app = tx.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))?;
    if app != crate::persistence::sqlite::conversation::sessions::APP_ID {
        return Err("Application identity changed".into());
    }
    if strategy == "rebuild_fts" {
        let mut present = false;
        for table in FTS_TABLES {
            if is_fts(&tx, table)? {
                tx.execute(
                    &format!("INSERT INTO {table}({table}) VALUES('rebuild')"),
                    [],
                )?;
                present = true;
            }
        }
        if !present {
            return Err("No FTS index".into());
        }
    } else if strategy == "reindex" {
        tx.execute_batch("REINDEX")?;
    } else {
        return Err("Unknown repair strategy".into());
    }
    verify(&tx)?;
    tx.commit()?;
    Ok(())
}
fn snapshot(path: &Path, directory: &Path) -> RepairResult<PathBuf> {
    private_directory(directory)?;
    let target = directory.join(path.file_name().ok_or("Missing file name")?);
    for ext in ["", "-wal", "-shm", "-journal"] {
        let src = with_suffix(path, ext);
        if ext.is_empty() || src.try_exists()? {
            if !src.symlink_metadata()?.is_file() {
                return Err("Unexpected database file type".into());
            }
            copy_snapshot_file(
                &src,
                &with_suffix(&target, ext),
                stat_db_file_identity(&src),
            )?;
        }
    }
    #[cfg(unix)]
    File::open(directory)?.sync_all()?;
    Ok(target)
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn repair(path: &Path, backup: bool, report: &mut Value) -> RepairResult<()> {
    check_test_isolation(path)?;
    if !path.symlink_metadata()?.is_file() {
        return Err("Expected a regular database".into());
    }
    let absolute = canonical(path);
    let path = absolute.as_path();
    preflight_db_writability(path, false)?;
    let _lock = fts_rebuild_admission(Some(path), Some(Duration::from_secs(120)))
        .ok_or("Repair lock unavailable")?;
    if dbfile::count_db_holders(path) != Some(0) {
        return Err("Database is in use or holder scan is incomplete".into());
    }
    dbfile::refuse_deleted_wal_generation(path)?;
    let fp = db_fingerprint(path)?;
    if persistent_repair_attempts_exhausted(path, &fp)? {
        return Err("Repeated repair failures for this database image".into());
    }
    let before = stat_db_file_identity(path).ok_or("File identity unavailable")?;
    let healthy = {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let app = db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))?;
        if app != crate::persistence::sqlite::conversation::sessions::APP_ID {
            return Err("Unrecognized database application ID".into());
        }
        match verify(&db) {
            Ok(()) => true,
            Err(e) => {
                let cause = e
                    .downcast_ref::<rusqlite::Error>()
                    .map(super::errors::classify_persistence_error);
                if cause.is_some_and(|v| !matches!(v, "corrupt" | "fts_index")) {
                    return Err(e);
                }
                false
            }
        }
    };
    if healthy {
        report["strategy"] = json!("already_healthy");
        return Ok(());
    }
    check_budget(path, backup)?;
    let sidecars = dbfile::stat_sqlite_sidecar_identity(path);
    let nonce = format!("{}-{}", stamp(), std::process::id());
    let source = if backup {
        let dest = with_suffix(path, &format!(".malformed-{nonce}"));
        let copy = snapshot(path, &dest)?;
        report["backup_path"] = json!(copy);
        copy
    } else {
        path.to_path_buf()
    };
    let scratch_dir = with_suffix(path, &format!(".repair-scratch-{nonce}"));
    let scratch = snapshot(&source, &scratch_dir)?;
    let _cleanup = Scratch(scratch_dir);
    let mut db = Connection::open_with_flags(&scratch, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let mut last = String::new();
    let mut chosen = None;
    for strategy in ["rebuild_fts", "reindex"] {
        match apply(&mut db, strategy) {
            Ok(()) => {
                chosen = Some(strategy);
                break;
            }
            Err(e) => last = e.to_string(),
        }
    }
    drop(db);
    let Some(strategy) = chosen else {
        if matches!(
            super::errors::classify_message(&last),
            "corrupt" | "fts_index"
        ) {
            record_outcome(path, &fp, false)?;
        }
        return Err(format!("No verified index repair. {last}").into());
    };
    if dbfile::count_db_holders(path) != Some(0)
        || stat_db_file_identity(path) != Some(before)
        || dbfile::stat_sqlite_sidecar_identity(path) != sidecars
        || db_fingerprint(path)? != fp
    {
        return Err("Database changed while checking repair".into());
    }
    dbfile::refuse_deleted_wal_generation(path)?;
    let mut live = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    if stat_db_file_identity(path) != Some(before) {
        return Err("Database was replaced".into());
    }
    apply(&mut live, strategy)?;
    drop(live);
    report["strategy"] = json!(strategy);
    let _ = record_outcome(path, &fp, true);
    Ok(())
}
pub fn repair_state_db_schema(path: &Path, backup: bool) -> Value {
    let mut report = json!({"repaired":false,"strategy":null,"backup_path":null,"error":null});
    match repair(path, backup, &mut report) {
        Ok(()) => report["repaired"] = json!(true),
        Err(e) => report["error"] = json!(e.to_string()),
    }
    report
}

crate::native::patterns::compiled!(
    FTS_OBJECT_PATTERN,
    r#"\A(?:messages_fts(_trigram|_cjk)?(_data|_idx|_content|_docsize|_config|_segdir|_segments)?)\z"#
);

crate::native::patterns::compiled!(INTEGRITY_TREE_PATTERN, r#"\bTree (\d+)\b"#);

crate::native::patterns::compiled!(
    INTEGRITY_MISSING_INDEX_PATTERN,
    r#"missing from index (\S+)"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        repaired,
    }
}

pub const REPAIR_LOCK_TIMEOUT_SECONDS: f64 = 120.0;
pub const REPAIR_LOCK_POLL_SECONDS: f64 = 0.1;
pub const REPAIR_SNAPSHOT_MIN_THROUGHPUT_BYTES_PER_SECOND: usize = 10 * 1024 * 1024;
pub const MAX_MALFORMED_BACKUPS: usize = 3;
pub const FINGERPRINT_SAMPLE_BYTES: usize = 65536;
pub const REPAIR_BACKUP_MIN_FREE_BYTES: usize = 256 * 1024 * 1024;
pub const REPAIR_BACKUP_FREE_FRACTION: f64 = 0.02;
pub const INTEGRITY_CHECK_LEASE_S: f64 = 900.0;
pub const INTEGRITY_CHECK_LEASE_RENEW_S: f64 = 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Report {
        repaired,
        strategy,
    }
}

crate::native::inputs::required! {
    Report {
        backup_path,
        repaired,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ledger {
        failed_attempts => 0,
        fingerprint,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_repair_attempted remove ["_repair_attempted"] => false,
    }
}

crate::native::inputs::assign! {
    Report {
        set_backup_path ["backup_path"],
        set_error ["error"],
        set_repair_attempted ["_repair_attempted"],
    }
    Result {
        set_journal_mode_before ["journal_mode_before"],
    }
}

crate::native::inputs::checks! {
    Report {
        has_repaired ["repaired"] truthy,
    }
    Result {
        has_repaired ["repaired"] truthy,
    }
}
