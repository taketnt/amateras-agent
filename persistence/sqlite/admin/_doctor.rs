//! Explicit health probes. An inconclusive probe is never classified as damage.
use super::{
    _backup::{copy_pages, Staged},
    _base::{facts, fail, io_error, open, sidecar, sql, timeout, AdminFile, ExclusiveLease},
};
use crate::persistence::core::{
    admin::{
        AdminResult, Facts, HealthCheckUnavailable, HealthReason, Holder, IntegrityOptions,
        RepairGuard,
    },
    errors::PersistenceError,
};
use rusqlite::Connection;
use serde_json::json;
use std::{
    fs,
    time::{Instant, UNIX_EPOCH},
};

pub struct SQLiteRepairGuard {
    db: Connection,
    _lease: Box<dyn ExclusiveLease>,
}
impl RepairGuard for SQLiteRepairGuard {
    fn wal_checkpoint_passive(&mut self) -> AdminResult<()> {
        self.db
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
            .map_err(sql)
    }
}

fn unavailable(message: &str) -> HealthReason {
    HealthReason::Unavailable(HealthCheckUnavailable(message.into()))
}

impl AdminFile {
    pub fn stats(&self) -> AdminResult<Facts> {
        let mut result =
            facts(json!({"path":self.path(),"exists":self.path().try_exists().map_err(io_error)?}));
        for (label, suffix) in [
            ("size_bytes", ""),
            ("wal_bytes", "-wal"),
            ("shm_bytes", "-shm"),
            ("journal_bytes", "-journal"),
        ] {
            result.insert(
                label.into(),
                json!(fs::metadata(sidecar(self.path(), suffix))
                    .map(|s| s.len())
                    .unwrap_or(0)),
            );
        }
        Ok(result)
    }
    pub fn change_stamp(&self) -> AdminResult<Option<u64>> {
        Ok(["", "-wal"]
            .into_iter()
            .filter_map(|suffix| {
                let time = fs::metadata(sidecar(self.path(), suffix))
                    .ok()?
                    .modified()
                    .ok()?
                    .duration_since(UNIX_EPOCH)
                    .ok()?;
                u64::try_from(time.as_nanos()).ok()
            })
            .max())
    }
    pub fn holder_count(&self) -> AdminResult<Option<usize>> {
        self.host
            .as_ref()
            .map(|h| h.holders(self.path()).map(|v| v.len()))
            .transpose()
    }
    pub fn deleted_sidecar_holders(&self) -> AdminResult<Vec<Holder>> {
        self.host()?.deleted_sidecars(self.path())
    }
    pub fn foreign_holders(&self) -> AdminResult<Vec<Holder>> {
        Ok(self
            .host()?
            .holders(self.path())?
            .into_iter()
            .filter(|(pid, _)| *pid != std::process::id())
            .collect())
    }
    pub fn held_refusal(&self, command: &str, _hint: Option<&str>) -> AdminResult<Option<String>> {
        let holders = self.host()?.holders(self.path())?;
        Ok((!holders.is_empty()).then(|| {
            format!(
                "Cannot run {command} while {} database holders remain",
                holders.len()
            )
        }))
    }
    pub fn live_writer_holds(&self) -> AdminResult<bool> {
        Ok(!self.host()?.holders(self.path())?.is_empty())
    }
    pub fn opens_cleanly(&self) -> AdminResult<Option<HealthReason>> {
        match self.reader().and_then(|db| {
            db.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(sql)
        }) {
            Ok(_) => Ok(None),
            Err(PersistenceError::CorruptStoreError(s)) => Ok(Some(HealthReason::Failed(s))),
            Err(_) => Ok(Some(unavailable("SQLite open probe unavailable"))),
        }
    }
    pub fn session_row_count(&self) -> AdminResult<u64> {
        self.reader()?
            .query_row("SELECT count(*) FROM sessions", [], |r| r.get(0))
            .map_err(sql)
    }
    pub fn write_health_reason(&self, should_fix: bool) -> AdminResult<Option<HealthReason>> {
        if !should_fix
            && fs::metadata(self.path()).map_err(io_error)?.len() > (1 << 30)
            && self.live_writer_holds().unwrap_or(true)
        {
            return Ok(Some(HealthReason::Skipped));
        }
        let probe = || -> AdminResult<()> {
            let stage = Staged::new(&std::env::temp_dir())?;
            let mut dst = open(&stage.0, true, 1.0)?;
            copy_pages(&self.reader()?, &mut dst, 10.0)?;
            let tx = dst.transaction().map_err(sql)?;
            tx.execute_batch("CREATE TABLE amateras_write_health_probe(value INTEGER); INSERT INTO amateras_write_health_probe VALUES(1);").map_err(sql)?;
            tx.rollback().map_err(sql)
        };
        Ok(match probe() {
            Ok(()) => None,
            Err(PersistenceError::CorruptStoreError(s)) => Some(HealthReason::Failed(s)),
            Err(_) => Some(unavailable("write probe unavailable on isolated snapshot")),
        })
    }
    pub fn integrity_findings(&self, options: IntegrityOptions) -> AdminResult<Vec<String>> {
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(vec!["absent".into()]);
        }
        let deadline = options
            .deadline_s
            .map(timeout)
            .transpose()?
            .map(|d| Instant::now() + d);
        let db = open(
            self.path(),
            false,
            options.deadline_s.unwrap_or(1.0).min(1.0),
        )?;
        if let Some(end) = deadline {
            db.progress_handler(1000, Some(move || Instant::now() >= end));
        }
        let kind = if options.quick {
            "quick_check"
        } else {
            "integrity_check"
        };
        let mut q = db
            .prepare(&format!(
                "PRAGMA {kind}({})",
                options.limit.clamp(1, 100000)
            ))
            .map_err(sql)?;
        let values = q
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(sql)?
            .collect::<rusqlite::Result<Vec<_>>>();
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return Ok(vec!["check-incomplete: deadline exceeded".into()]);
        }
        let values = values.map_err(sql)?;
        if values.is_empty() {
            return Err(fail("integrity probe returned no result"));
        }
        Ok(values)
    }
    pub fn integrity_check(&self, deadline_s: Option<f64>) -> AdminResult<String> {
        self.integrity_findings(IntegrityOptions {
            deadline_s,
            limit: 1,
            quick: true,
        })?
        .into_iter()
        .next()
        .ok_or_else(|| fail("empty check result"))
    }
    pub fn has_structural_damage(&self) -> AdminResult<bool> {
        match self.integrity_check(None) {
            Ok(s) if s == "ok" || s == "absent" => Ok(false),
            Ok(s) if s.starts_with("check-") => Err(fail(s)),
            Ok(_) | Err(PersistenceError::CorruptStoreError(_)) => Ok(true),
            Err(e) => Err(e),
        }
    }
    pub fn exclusive_repair_guard(&mut self) -> AdminResult<SQLiteRepairGuard> {
        self.require_writable("repair")?;
        let lease = self.host()?.exclusive(self.path())?;
        if !self.host()?.holders(self.path())?.is_empty() {
            return Err(PersistenceError::contention("database held"));
        }
        Ok(SQLiteRepairGuard {
            db: self.writer("repair")?,
            _lease: lease,
        })
    }
    pub fn journal_mode(&self) -> AdminResult<Option<String>> {
        if !self.path().try_exists().map_err(io_error)? {
            return Ok(None);
        }
        self.reader()?
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .map(Some)
            .map_err(sql)
    }
    pub fn set_journal_mode(&mut self, mode: &str, _force: bool) -> AdminResult<(String, String)> {
        self.require_writable("journal mode")?;
        let mode = mode.to_ascii_lowercase();
        if !matches!(mode.as_str(), "wal" | "delete") {
            return Err(fail("invalid journal mode"));
        }
        let _lease = self.host()?.exclusive(self.path())?;
        let old = self
            .journal_mode()?
            .ok_or_else(|| fail("database absent"))?;
        if old == mode {
            return Ok((old, mode));
        }
        if mode == "wal" && !self.host()?.wal_safe(self.path())? {
            return Err(fail("WAL safety not established"));
        }
        if !self.host()?.holders(self.path())?.is_empty() {
            return Err(PersistenceError::contention("database held"));
        }
        let db = self.writer("journal mode")?;
        db.busy_timeout(std::time::Duration::ZERO).map_err(sql)?;
        let changed: String = db
            .query_row(&format!("PRAGMA journal_mode={mode}"), [], |r| r.get(0))
            .map_err(sql)?;
        drop(db);
        if changed != mode || self.journal_mode()?.as_deref() != Some(mode.as_str()) {
            return Err(fail("journal mode change was not persisted"));
        }
        Ok((old, changed))
    }
}

pub const WRITE_PROBE_SNAPSHOT_MAX_BYTES: usize = 1 << 30;
