//! Durable execution ledger. Every state transition is conditional and committed
//! before the caller can dispatch work or acknowledge the result.
use super::{
    constants::CLAIM_TTL_INACTIVITY_HEADROOM,
    jobs_error_text::sanitize_persisted_error,
    jobs_time::{now_epoch, parse_aware, utc_iso},
    occurrences::scheduled_instant,
};
use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Result, Row, TransactionBehavior,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::OnceLock,
    time::Duration,
};
pub const MAX_TERMINAL_EXECUTIONS: usize = 1000;
pub const HANDOFF_ADOPTION_GRACE_SECONDS: f64 = 30.;
pub const LIVE_OWNER_STALE_CLAIM_FLOOR_SECONDS: f64 = 7200.;
pub const FIRER_FINISHED_STATES: [&str; 3] = ["completed", "failed", "cancelled"];
pub const LEDGER_BUSY_TIMEOUT_MS: u64 = 30000;
const TABLE:&str="CREATE TABLE IF NOT EXISTS executions(
 id TEXT PRIMARY KEY,job_id TEXT NOT NULL,source TEXT NOT NULL,process_id TEXT NOT NULL,
 pid INTEGER NOT NULL,process_started_at INTEGER,status TEXT NOT NULL CHECK(status IN ('claimed','running','completed','failed','unknown','cancelled','missed')),
 handoff_pending INTEGER NOT NULL DEFAULT 0,handoff_started_at REAL,claimed_at TEXT NOT NULL,
 started_at TEXT,finished_at TEXT,error TEXT,delivery_outcome TEXT,scheduled_instant TEXT,progress_at TEXT)";
const GONE:&str="Scheduler restarted after this execution's owner exited before a durable terminal state; whether side effects ran is unknown.";
const WEDGED:&str="Owner process is still alive but the claim outlived the derived stale bound; treated as wedged (#115692). The process was not terminated; whether side effects ran is unknown.";
#[derive(Clone, Debug, PartialEq)]
pub struct Execution {
    pub id: String,
    pub job_id: String,
    pub source: String,
    pub process_id: String,
    pub pid: u32,
    pub process_started_at: Option<i64>,
    pub status: String,
    pub handoff_pending: bool,
    pub handoff_started_at: Option<f64>,
    pub claimed_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub delivery_outcome: Option<String>,
    pub scheduled_instant: Option<String>,
    pub progress_at: Option<String>,
}
impl Execution {
    fn read(row: &Row<'_>) -> Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            job_id: row.get("job_id")?,
            source: row.get("source")?,
            process_id: row.get("process_id")?,
            pid: row.get("pid")?,
            process_started_at: row.get("process_started_at")?,
            status: row.get("status")?,
            handoff_pending: row.get("handoff_pending")?,
            handoff_started_at: row.get("handoff_started_at")?,
            claimed_at: row.get("claimed_at")?,
            started_at: row.get("started_at")?,
            finished_at: row.get("finished_at")?,
            error: row.get("error")?,
            delivery_outcome: row.get("delivery_outcome")?,
            scheduled_instant: row.get("scheduled_instant")?,
            progress_at: row.get("progress_at")?,
        })
    }
    fn active(&self) -> bool {
        matches!(self.status.as_str(), "claimed" | "running")
    }
    fn in_handoff(&self, now: f64) -> bool {
        self.handoff_pending
            && self
                .handoff_started_at
                .is_some_and(|t| now - t < HANDOFF_ADOPTION_GRACE_SECONDS)
    }
}

fn fetch(db: &Connection, id: &str) -> Result<Option<Execution>> {
    db.query_row("SELECT * FROM executions WHERE id=?", [id], Execution::read)
        .optional()
}
fn prune(db: &Connection) -> Result<()> {
    db.execute("DELETE FROM executions WHERE id IN (SELECT id FROM executions WHERE status IN ('completed','failed','unknown','cancelled','missed') ORDER BY julianday(finished_at) DESC,finished_at DESC,julianday(claimed_at) DESC,claimed_at DESC,id DESC LIMIT -1 OFFSET ?)",[MAX_TERMINAL_EXECUTIONS])?;
    Ok(())
}
fn initialize(db: &mut Connection) -> Result<()> {
    db.busy_timeout(Duration::from_millis(LEDGER_BUSY_TIMEOUT_MS))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(TABLE)?;
    let sql: String = tx.query_row(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name='executions'",
        [],
        |r| r.get(0),
    )?;
    let mut query = tx.prepare("SELECT name FROM pragma_table_info('executions')")?;
    let cols = query
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>>>()?;
    drop(query);
    if !sql.contains("'missed'") {
        // Copy only a known schema. Never discard columns added by a newer writer.
        let known = [
            "id",
            "job_id",
            "source",
            "process_id",
            "pid",
            "process_started_at",
            "status",
            "handoff_pending",
            "handoff_started_at",
            "claimed_at",
            "started_at",
            "finished_at",
            "error",
            "delivery_outcome",
            "scheduled_instant",
            "progress_at",
        ];
        if cols.iter().any(|c| !known.contains(&c.as_str())) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let names = cols.join(",");
        tx.execute_batch("ALTER TABLE executions RENAME TO executions_pre_widen")?;
        tx.execute_batch(TABLE)?;
        tx.execute_batch(&format!("INSERT INTO executions({names}) SELECT {names} FROM executions_pre_widen;DROP TABLE executions_pre_widen;"))?;
    } else {
        for (name, ty) in [
            ("handoff_pending", "INTEGER NOT NULL DEFAULT 0"),
            ("handoff_started_at", "REAL"),
            ("delivery_outcome", "TEXT"),
            ("scheduled_instant", "TEXT"),
            ("progress_at", "TEXT"),
        ] {
            if !cols.iter().any(|c| c == name) {
                tx.execute_batch(&format!("ALTER TABLE executions ADD COLUMN {name} {ty}"))?
            }
        }
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS idx_executions_job_claimed ON executions(job_id,claimed_at DESC,id DESC);
 CREATE INDEX IF NOT EXISTS idx_executions_status_claimed ON executions(status,claimed_at DESC,id DESC);
 CREATE INDEX IF NOT EXISTS idx_executions_occurrence ON executions(job_id,scheduled_instant) WHERE status='completed';")?;
    tx.commit()
}

pub fn live_owner_stale_after_seconds(inactivity: f64, script_timeout: f64) -> Option<f64> {
    (inactivity.is_finite() && inactivity > 0.).then(|| {
        (inactivity * CLAIM_TTL_INACTIVITY_HEADROOM as f64)
            .max(script_timeout)
            .max(LIVE_OWNER_STALE_CLAIM_FLOOR_SECONDS)
    })
}
pub(super) fn process_start(pid: u32) -> std::io::Result<i64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(19))
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| std::io::Error::other("unknown process start"))
}
pub(super) fn owner_live(pid: u32, start: Option<i64>) -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    match process_start(pid) {
        Ok(current) => start.map_or(pid == std::process::id(), |expected| expected == current),
        Err(e) => {
            e.kind() != std::io::ErrorKind::NotFound || !Path::new("/proc/self/stat").exists()
        }
    }
}
fn new_id(db: &Connection) -> Result<String> {
    let mut id: [u8; 16] = db.query_row("SELECT randomblob(16)", [], |r| r.get(0))?;
    id[6] = (id[6] & 15) | 64;
    id[8] = (id[8] & 63) | 128;
    Ok(format!("{:032x}", u128::from_be_bytes(id)))
}

pub struct Ledger {
    db: Connection,
    process_id: String,
    pid: u32,
    started: Option<i64>,
    clock: fn() -> f64,
    live: fn(u32, Option<i64>) -> bool,
}
impl Ledger {
    pub fn open(home: &Path) -> std::result::Result<Self, String> {
        let dir = home.join("cron");
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).map_err(|e| e.to_string())?;
        if !dir.symlink_metadata().map_err(|e| e.to_string())?.is_dir() {
            return Err("invalid cron directory".into());
        }
        let path = dir.join("executions.db");
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        if let Err(e) = options.open(&path) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.to_string());
            }
        }
        Connection::open_with_flags(
            crate::amateras_constants::resolve_parent(&path)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .and_then(Self::from_connection)
        .map_err(|e| e.to_string())
    }
    pub fn from_connection(mut db: Connection) -> Result<Self> {
        initialize(&mut db)?;
        static PROCESS: OnceLock<String> = OnceLock::new();
        let pid = std::process::id();
        let id = new_id(&db)?;
        Ok(Self {
            db,
            pid,
            started: process_start(pid).ok(),
            process_id: PROCESS.get_or_init(|| id).clone(),
            clock: now_epoch,
            live: owner_live,
        })
    }
    pub fn get_execution(&self, id: &str) -> Result<Option<Execution>> {
        fetch(&self.db, id)
    }
    fn update(
        &self,
        id: &str,
        sql: &str,
        args: impl rusqlite::Params,
        terminal: bool,
    ) -> Result<Option<Execution>> {
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        if tx.execute(sql, args)? != 1 {
            return Ok(None);
        }
        if terminal {
            prune(&tx)?
        }
        let row = fetch(&tx, id)?;
        tx.commit()?;
        Ok(row)
    }
    pub fn create_execution(
        &mut self,
        job: &str,
        source: &str,
        instant: Option<&str>,
    ) -> Result<Execution> {
        let id = new_id(&self.db)?;
        self.update(&id,"INSERT INTO executions(id,job_id,source,process_id,pid,process_started_at,status,claimed_at,scheduled_instant) VALUES(?,?,?,?,?,?,'claimed',?,?)",
 params![id,job,source,self.process_id,self.pid,self.started,utc_iso((self.clock)()),instant.and_then(scheduled_instant)],false)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
    }
    pub fn set_execution_occurrence(&mut self, id: &str, instant: Option<&str>) -> Result<()> {
        if self.db.execute("UPDATE executions SET scheduled_instant=? WHERE id=? AND status='claimed' AND handoff_pending=0 AND process_id=? AND pid=?",params![instant.and_then(scheduled_instant),id,self.process_id,self.pid])?!=1{return Err(rusqlite::Error::QueryReturnedNoRows)}
        Ok(())
    }
    pub fn mark_execution_handoff_pending(&mut self, id: &str) -> Result<Option<Execution>> {
        self.update(id,"UPDATE executions SET handoff_pending=1,handoff_started_at=? WHERE id=? AND status='claimed' AND process_id=? AND pid=?",params![(self.clock)(),id,self.process_id,self.pid],false)
    }
    pub fn adopt_claimed_execution(&mut self, id: &str) -> Result<Option<Execution>> {
        self.update(id,"UPDATE executions SET process_id=?,pid=?,process_started_at=?,status='running',started_at=?,handoff_pending=0,handoff_started_at=NULL WHERE id=? AND status='claimed' AND handoff_pending=1",params![self.process_id,self.pid,self.started,utc_iso((self.clock)()),id],false)
    }
    pub fn mark_execution_running(&mut self, id: &str) -> Result<Option<Execution>> {
        self.update(id,"UPDATE executions SET status='running',started_at=?,handoff_pending=0,handoff_started_at=NULL WHERE id=? AND status='claimed' AND handoff_pending=0 AND process_id=? AND pid=?",params![utc_iso((self.clock)()),id,self.process_id,self.pid],false)
    }
    pub fn touch_execution_progress(&self, id: &str) -> Result<bool> {
        Ok(self.db.execute("UPDATE executions SET progress_at=? WHERE id=? AND status IN ('claimed','running') AND process_id=? AND pid=?",params![utc_iso((self.clock)()),id,self.process_id,self.pid])?==1)
    }

    pub fn finish_execution(
        &mut self,
        id: &str,
        success: bool,
        error: Option<&str>,
        delivery: Option<&str>,
        cancelled: bool,
    ) -> Result<Option<Execution>> {
        let status = if cancelled {
            "cancelled"
        } else if success {
            "completed"
        } else {
            "failed"
        };
        let detail = (!success).then(|| {
            sanitize_persisted_error(error.filter(|s| !s.is_empty()).unwrap_or("unknown failure"))
        });
        self.update(id,"UPDATE executions SET status=?,finished_at=?,error=?,handoff_pending=0,handoff_started_at=NULL,delivery_outcome=? WHERE id=? AND status IN ('claimed','running') AND process_id=? AND pid=?",params![status,utc_iso((self.clock)()),detail,delivery,id,self.process_id,self.pid],true)
    }
    /// Close a failed submission without racing a worker that already started
    /// or adopted it. The failure must not overwrite a terminal receipt.
    pub fn settle_unstarted_execution(&mut self, id: &str, job: &str, error: &str) -> Result<bool> {
        let detail = sanitize_persisted_error(error);
        Ok(self.update(
            id,
            "UPDATE executions SET status='failed',finished_at=?,error=?,handoff_pending=0,handoff_started_at=NULL
             WHERE id=? AND job_id=? AND status='claimed' AND process_id=? AND pid=?",
            params![utc_iso((self.clock)()),detail,id,job,self.process_id,self.pid],
            true,
        )?.is_some())
    }

    pub fn record_missed_occurrences(
        &mut self,
        job: &str,
        count: i64,
        first: Option<&str>,
        detail: &str,
    ) -> Result<Option<Execution>> {
        if count < 1 {
            return Ok(None);
        }
        let id = new_id(&self.db)?;
        let now = utc_iso((self.clock)());
        self.update(&id,"INSERT INTO executions(id,job_id,source,process_id,pid,process_started_at,status,claimed_at,finished_at,error,scheduled_instant) VALUES(?,?,'scheduler',?,?,?,'missed',?,?,?,?)",params![id,job,self.process_id,self.pid,self.started,now,now,format!("missed ×{count} ({detail})"),first.and_then(scheduled_instant)],true)
    }
    fn row_owner_live(&self, row: &Execution) -> bool {
        if row.process_id == self.process_id {
            row.status != "unknown"
        } else {
            (self.live)(row.pid, row.process_started_at)
        }
    }
    pub fn execution_owner_live(&self, id: &str, job: &str) -> Result<bool> {
        Ok(fetch(&self.db, id)?.is_some_and(|r| {
            r.job_id == job && (r.active() || r.status == "unknown") && self.row_owner_live(&r)
        }))
    }
    pub fn recover_receipted_execution(
        &mut self,
        id: &str,
        job: &str,
        success: bool,
        error: Option<&str>,
        delivery: Option<&str>,
    ) -> Result<Option<Execution>> {
        let now = utc_iso((self.clock)());
        let detail = (!success).then(|| {
            sanitize_persisted_error(error.filter(|s| !s.is_empty()).unwrap_or("unknown failure"))
        });
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let Some(row) = fetch(&tx, id)? else {
            return Ok(None);
        };
        if row.job_id != job
            || !(row.active() || row.status == "unknown")
            || self.row_owner_live(&row)
        {
            return Ok(None);
        }
        tx.execute("UPDATE executions SET status=?,finished_at=?,error=?,handoff_pending=0,handoff_started_at=NULL,delivery_outcome=? WHERE id=?",params![if success{"completed"}else{"failed"},now,detail,delivery,id])?;
        prune(&tx)?;
        let result = fetch(&tx, id)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn settle_delivery_outcome(&self, id: &str, outcome: &str) -> Result<bool> {
        Ok(self.db.execute("UPDATE executions SET delivery_outcome=? WHERE id=? AND delivery_outcome='queued' AND status IN ('completed','failed','unknown')",[outcome,id])?==1)
    }
    pub fn give_up_execution(&mut self, id: &str, reason: &str) -> Result<bool> {
        Ok(self.update(id,"UPDATE executions SET status='unknown',finished_at=?,error=?,handoff_pending=0,handoff_started_at=NULL WHERE id=? AND status IN ('claimed','running') AND process_id=? AND pid=?",params![utc_iso((self.clock)()),reason,id,self.process_id,self.pid],true)?.is_some())
    }
    pub fn recover_interrupted_executions(&mut self, stale_after: Option<f64>) -> Result<usize> {
        self.recover(None, None, stale_after, GONE)
    }
    pub(super) fn recover_job(&mut self, job: &str) -> Result<usize> {
        self.recover(None, Some(job), None, GONE)
    }
    pub fn terminalize_dead_owner(&mut self, id: &str, reason: &str) -> Result<bool> {
        Ok(self.recover(Some(id), None, None, reason)? == 1)
    }
    fn recover(
        &mut self,
        id: Option<&str>,
        job: Option<&str>,
        stale_after: Option<f64>,
        reason: &str,
    ) -> Result<usize> {
        let now = (self.clock)();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut q=tx.prepare("SELECT * FROM executions WHERE status IN ('claimed','running') AND (?1 IS NULL OR id=?1) AND (?2 IS NULL OR job_id=?2)")?;
        let candidates = q
            .query_map([id, job], Execution::read)?
            .collect::<Result<Vec<_>>>()?;
        drop(q);
        let mut changed = 0;
        for row in candidates {
            if row.process_id == self.process_id || row.in_handoff(now) {
                continue;
            }
            let detail = if (self.live)(row.pid, row.process_started_at) {
                let Some(seconds) = stale_after.filter(|t| t.is_finite() && *t > 0.) else {
                    continue;
                };
                let Some(stamp) = parse_aware(
                    row.progress_at
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&row.claimed_at),
                ) else {
                    continue;
                };
                if now - stamp <= seconds {
                    continue;
                }
                WEDGED
            } else {
                reason
            };
            changed+=tx.execute("UPDATE executions SET status='unknown',finished_at=?,error=?,handoff_pending=0,handoff_started_at=NULL WHERE id=? AND status=? AND process_id=? AND pid=? AND handoff_pending=? AND handoff_started_at IS ? AND claimed_at=? AND progress_at IS ?",params![utc_iso(now),detail,row.id,row.status,row.process_id,row.pid,row.handoff_pending,row.handoff_started_at,row.claimed_at,row.progress_at])?;
        }
        if changed > 0 {
            prune(&tx)?
        }
        tx.commit()?;
        Ok(changed)
    }
    pub fn list_executions(
        &self,
        job: Option<&str>,
        limit: i64,
        before: Option<&str>,
    ) -> Result<Vec<Execution>> {
        let mut q=self.db.prepare("SELECT * FROM executions WHERE (?1 IS NULL OR job_id=?1) AND (?2 IS NULL OR (julianday(claimed_at),claimed_at)<(julianday(?2),?2)) ORDER BY julianday(claimed_at) DESC,claimed_at DESC,id DESC LIMIT ?3")?;
        let rows = q.query_map(params![job, before, limit.clamp(1, 500)], Execution::read)?;
        rows.collect()
    }
    pub fn latest_execution(&self, job: &str) -> Result<Option<Execution>> {
        Ok(self.list_executions(Some(job), 1, None)?.pop())
    }
    pub fn live_inflight_execution(&self, job: &str) -> Result<Option<Execution>> {
        let row=self.db.query_row("SELECT * FROM executions WHERE job_id=? AND status!='missed' ORDER BY julianday(claimed_at) DESC,claimed_at DESC,id DESC LIMIT 1",[job],Execution::read).optional()?;
        Ok(row.filter(|r| r.active() && (self.live)(r.pid, r.process_started_at)))
    }
    pub fn cancellable_execution(&self, job: &str) -> Result<Option<Execution>> {
        Ok(self.live_executions(&[job])?.remove(job))
    }
    pub fn live_executions(&self, jobs: &[&str]) -> Result<HashMap<String, Execution>> {
        self.by_job(jobs, true)
    }
    pub fn latest_executions(&self, jobs: &[&str]) -> Result<HashMap<String, Execution>> {
        self.by_job(jobs, false)
    }
    fn by_job(&self, jobs: &[&str], live: bool) -> Result<HashMap<String, Execution>> {
        let ids = jobs
            .iter()
            .copied()
            .filter(|s| !s.is_empty())
            .collect::<HashSet<_>>();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let placeholders = vec!["?"; ids.len()].join(",");
        let active = if live {
            " AND status IN ('claimed','running')"
        } else {
            ""
        };
        let mut q=self.db.prepare(&format!("SELECT * FROM executions WHERE job_id IN ({placeholders}){active} ORDER BY julianday(claimed_at) DESC,claimed_at DESC,id DESC"))?;
        let mut map = HashMap::new();
        for r in q.query_map(rusqlite::params_from_iter(ids), Execution::read)? {
            let row = r?;
            if !map.contains_key(&row.job_id) && (!live || self.row_owner_live(&row)) {
                map.insert(row.job_id.clone(), row);
            }
        }
        Ok(map)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        process_started_at,
        status,
    }
}

crate::native::inputs::required! {
    Record {
        pid,
    }
    Row {
        claimed_at,
        handoff_pending,
        handoff_started_at,
        id,
        job_id,
        pid,
        process_id,
        process_started_at,
        progress_at,
        status,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn separate_connections_compete_for_one_handoff() {
        use std::sync::Barrier;
        let home =
            std::env::temp_dir().join(format!("amateras-race-{}", new_id(&ledger().db).unwrap()));
        let mut parent = Ledger::open(&home).unwrap();
        let id = parent.create_execution("j", "scheduler", None).unwrap().id;
        parent.mark_execution_handoff_pending(&id).unwrap();
        let barrier = Barrier::new(4);
        std::thread::scope(|scope| {
            let workers = (0..4)
                .map(|index| {
                    let mut worker = Ledger::open(&home).unwrap();
                    worker.process_id = format!("worker-{index}");
                    let barrier = &barrier;
                    let id = &id;
                    scope.spawn(move || {
                        barrier.wait();
                        if worker.adopt_claimed_execution(id).unwrap().is_none() {
                            return false;
                        }
                        worker
                            .finish_execution(id, true, None, None, false)
                            .unwrap()
                            .is_some()
                    })
                })
                .collect::<Vec<_>>();
            assert_eq!(
                workers
                    .into_iter()
                    .map(|w| w.join().unwrap())
                    .filter(|won| *won)
                    .count(),
                1
            );
        });
        assert_eq!(
            parent.get_execution(&id).unwrap().unwrap().status,
            "completed"
        );
        drop(parent);
        fs::remove_dir_all(home).unwrap();
    }
    use super::*;
    fn ledger() -> Ledger {
        let mut l = Ledger::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        l.clock = || 100.;
        l
    }
    #[test]
    fn handoff_is_exclusive() {
        let mut l = ledger();
        let id = l.create_execution("j", "manual", None).unwrap().id;
        assert!(l.adopt_claimed_execution(&id).unwrap().is_none());
        l.mark_execution_handoff_pending(&id).unwrap().unwrap();
        assert!(l.mark_execution_running(&id).unwrap().is_none());
        assert!(l.set_execution_occurrence(&id, None).is_err());
        let original = std::mem::replace(&mut l.process_id, "adopter".into());
        assert_eq!(
            l.adopt_claimed_execution(&id).unwrap().unwrap().status,
            "running"
        );
        assert!(l.adopt_claimed_execution(&id).unwrap().is_none());
        assert!(l.touch_execution_progress(&id).unwrap());
        l.process_id = original;
        assert!(!l.touch_execution_progress(&id).unwrap());
        assert!(l
            .finish_execution(&id, true, None, None, false)
            .unwrap()
            .is_none());
    }
    #[test]
    fn failed_submission_only_closes_the_matching_unstarted_attempt() {
        let mut l = ledger();
        let id = l.create_execution("j", "scheduler", None).unwrap().id;
        assert!(!l
            .settle_unstarted_execution(&id, "other", "mismatch")
            .unwrap());
        assert!(l
            .settle_unstarted_execution(&id, "j", "submit failed")
            .unwrap());
        assert!(!l.settle_unstarted_execution(&id, "j", "duplicate").unwrap());
        assert_eq!(l.get_execution(&id).unwrap().unwrap().status, "failed");
        let id = l.create_execution("j", "scheduler", None).unwrap().id;
        l.mark_execution_running(&id).unwrap().unwrap();
        assert!(!l
            .settle_unstarted_execution(&id, "j", "late rejection")
            .unwrap());
        assert_eq!(l.get_execution(&id).unwrap().unwrap().status, "running");
    }
    #[test]
    fn recovery_waits_for_handoff_and_does_not_repeat_side_effects() {
        let mut l = ledger();
        let id = l.create_execution("j", "manual", None).unwrap().id;
        l.mark_execution_handoff_pending(&id).unwrap();
        l.process_id = "other".into();
        l.live = |_, _| false;
        l.clock = || 129.;
        assert_eq!(l.recover_interrupted_executions(None).unwrap(), 0);
        l.clock = || 130.;
        assert_eq!(l.recover_job("unrelated").unwrap(), 0);
        assert_eq!(l.recover_job("j").unwrap(), 1);
        assert_eq!(l.recover_interrupted_executions(None).unwrap(), 0);
        assert_eq!(l.get_execution(&id).unwrap().unwrap().status, "unknown");
        assert!(l
            .recover_receipted_execution(&id, "wrong", true, None, None)
            .unwrap()
            .is_none());
        let row = l
            .recover_receipted_execution(&id, "j", true, None, Some("queued"))
            .unwrap()
            .unwrap();
        assert_eq!(row.status, "completed");
        assert!(l.settle_delivery_outcome(&id, "sent").unwrap());
        assert!(!l.settle_delivery_outcome(&id, "failed").unwrap());
    }
    #[test]
    fn recent_progress_protects_live_owners() {
        let mut l = ledger();
        let id = l.create_execution("j", "manual", None).unwrap().id;
        l.clock = || 7200.;
        l.touch_execution_progress(&id).unwrap();
        l.clock = || 9000.;
        l.process_id = "other".into();
        l.live = |_, _| true;
        assert_eq!(l.recover_interrupted_executions(Some(7200.)).unwrap(), 0);
        l.clock = || 14401.;
        assert_eq!(l.recover_interrupted_executions(Some(7200.)).unwrap(), 1);
        assert_eq!(live_owner_stale_after_seconds(10., 30.), Some(7200.));
        assert_eq!(live_owner_stale_after_seconds(0., 30.), None);
    }
    #[test]
    fn durable_reopen_and_prune_only_terminal() {
        let home = std::env::temp_dir().join(format!("amateras-cron-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let mut l = Ledger::open(&home).unwrap();
        let id = l.create_execution("a", "manual", None).unwrap().id;
        l.mark_execution_running(&id).unwrap();
        drop(l);
        let mut l = Ledger::open(&home).unwrap();
        assert_eq!(l.cancellable_execution("a").unwrap().unwrap().id, id);
        assert_eq!(
            l.record_missed_occurrences("a", 2, None, "late")
                .unwrap()
                .unwrap()
                .status,
            "missed"
        );
        assert_eq!(l.live_inflight_execution("a").unwrap().unwrap().id, id);
        l.db.execute_batch("WITH RECURSIVE seq(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM seq WHERE x<1003)
 INSERT INTO executions(id,job_id,source,process_id,pid,status,claimed_at,finished_at) SELECT 'done'||x,'b','scheduler','owner',1,'completed','2024-01-01','2024-01-01' FROM seq").unwrap();
        prune(&l.db).unwrap();
        assert_eq!(
            l.db.query_row("SELECT COUNT(*) FROM executions", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            1001
        );
        assert!(l.get_execution(&id).unwrap().is_some());
        drop(l);
        fs::remove_dir_all(home).unwrap();
    }
}
