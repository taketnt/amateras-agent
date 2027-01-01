//! Single-claim durable handoff from cron workers to the gateway. Once
//! dispatch begins a lost acknowledgement is never retried automatically.
use super::{
    executions::{owner_live, process_start},
    jobs_error_text::sanitize_persisted_error,
    jobs_time::{now_epoch, utc_iso},
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Result, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};
pub const MAX_TERMINAL_DELIVERIES: usize = 1000;
pub const DEFAULT_DELIVERY_WAIT_TIMEOUT_SECONDS: u64 = 300;
static PROCESS: OnceLock<String> = OnceLock::new();
static ACTIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
const TABLES:&str="CREATE TABLE IF NOT EXISTS deliveries(
execution_id TEXT PRIMARY KEY,job_json TEXT NOT NULL,content TEXT NOT NULL,
for_failure INTEGER NOT NULL DEFAULT 0,status TEXT NOT NULL CHECK(status IN ('pending','delivering','delivered','failed','unknown','suppressed')),
owner_process_id TEXT,owner_pid INTEGER,owner_started_at INTEGER,created_at TEXT NOT NULL,finished_at TEXT,error TEXT);
CREATE TABLE IF NOT EXISTS delivery_tombstones(execution_id TEXT PRIMARY KEY,
terminal_status TEXT NOT NULL CHECK(terminal_status IN ('delivered','failed','unknown','suppressed')),finished_at TEXT);";
pub fn queue_path(home: &Path) -> PathBuf {
    home.join("cron").join("deliveries.db")
}
fn initialize(db: &mut Connection) -> Result<()> {
    db.busy_timeout(Duration::from_secs(30))?;
    db.pragma_update(None, "synchronous", "FULL")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(TABLES)?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('deliveries') WHERE name='for_failure')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        tx.execute_batch(
            "ALTER TABLE deliveries ADD COLUMN for_failure INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    for (table,columns) in [("deliveries","execution_id,job_json,content,for_failure,status,owner_process_id,owner_pid,owner_started_at,created_at,finished_at,error"),("delivery_tombstones","execution_id,terminal_status,finished_at")]{
let schema:String=tx.query_row("SELECT sql FROM sqlite_master WHERE type='table' AND name=?",[table],|r|r.get(0))?;
if !schema.contains("'suppressed'"){
tx.execute_batch(&format!("ALTER TABLE {table} RENAME TO {table}_old; {TABLES} INSERT INTO {table} ({columns}) SELECT {columns} FROM {table}_old; DROP TABLE {table}_old;"))?;
}}
    tx.commit()
}
fn prune(db: &Connection, keep: usize) -> Result<()> {
    db.execute("UPDATE deliveries SET job_json='{}',content='' WHERE status IN ('delivered','failed','unknown','suppressed') AND (job_json!='{}' OR content!='')",[])?;
    let expired="FROM deliveries WHERE status IN ('delivered','failed','unknown','suppressed') ORDER BY julianday(finished_at) DESC,finished_at DESC,julianday(created_at) DESC,created_at DESC,execution_id DESC LIMIT -1 OFFSET ?";
    db.execute(&format!("INSERT OR IGNORE INTO delivery_tombstones(execution_id,terminal_status,finished_at) SELECT execution_id,status,finished_at {expired}"),[keep])?;
    db.execute(
        &format!("DELETE FROM deliveries WHERE execution_id IN (SELECT execution_id {expired})"),
        [keep],
    )?;
    Ok(())
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryStatus {
    pub execution_id: String,
    pub status: String,
    pub finished_at: Option<String>,
    pub error: Option<String>,
}
impl DeliveryStatus {
    pub fn terminal(&self) -> bool {
        matches!(
            self.status.as_str(),
            "delivered" | "failed" | "suppressed" | "unknown"
        )
    }
    pub fn delivery_error(&self) -> Option<String> {
        matches!(self.status.as_str(), "failed" | "unknown").then(|| {
            self.error
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("delivery {}", self.status))
        })
    }
}
fn status(db: &Connection, id: &str) -> Result<Option<DeliveryStatus>> {
    db.query_row("SELECT status,finished_at,error FROM deliveries WHERE execution_id=?1 UNION ALL SELECT terminal_status,finished_at,NULL FROM delivery_tombstones WHERE execution_id=?1 LIMIT 1",[id],|r|Ok(DeliveryStatus{execution_id:id.to_owned(),status:r.get(0)?,finished_at:r.get(1)?,error:r.get(2)?})).optional()
}
pub struct DeliveryClaim {
    execution_id: String,
    pub job: Value,
    pub content: String,
    pub for_failure: bool,
}
impl DeliveryClaim {
    pub fn execution_id(&self) -> &str {
        &self.execution_id
    }
}
impl Drop for DeliveryClaim {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.execution_id);
    }
}
pub struct DeliveryEvent {
    pub job: Value,
    pub status: DeliveryStatus,
    pub for_failure: bool,
}
pub struct DeliveryQueue {
    db: Connection,
    process_id: String,
    pid: u32,
    started: Option<i64>,
}
impl DeliveryQueue {
    pub fn open(home: &Path) -> std::result::Result<Self, String> {
        let path = queue_path(home);
        let dir = path.parent().ok_or("missing cron directory")?;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir).map_err(|e| e.to_string())?;
        if !dir.symlink_metadata().map_err(|e| e.to_string())?.is_dir() {
            return Err("invalid cron directory".into());
        }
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
        let db = Connection::open_with_flags(
            crate::amateras_constants::resolve_parent(&path)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
        Self::from_connection(db).map_err(|e| e.to_string())
    }
    pub fn from_connection(mut db: Connection) -> Result<Self> {
        initialize(&mut db)?;
        let id: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let pid = std::process::id();
        Ok(Self {
            db,
            pid,
            started: process_start(pid).ok(),
            process_id: PROCESS.get_or_init(|| id).clone(),
        })
    }
    pub fn get_status(&self, id: &str) -> Result<Option<DeliveryStatus>> {
        status(&self.db, id)
    }
    pub fn enqueue(
        &mut self,
        id: &str,
        job: &Value,
        content: &str,
        for_failure: bool,
    ) -> Result<DeliveryStatus> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(row) = status(&tx, id)? {
            return Ok(row);
        }
        tx.execute("INSERT INTO deliveries(execution_id,job_json,content,for_failure,status,created_at) VALUES(?,?,?,?,'pending',?)",params![id,job.to_string(),content,for_failure,utc_iso(now_epoch())])?;
        let row = status(&tx, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(row)
    }
    pub fn claim_next(&mut self, only: Option<&str>) -> Result<Option<DeliveryClaim>> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((id,job,content,for_failure))=tx.query_row("SELECT execution_id,job_json,content,for_failure FROM deliveries WHERE status='pending' AND (?1 IS NULL OR execution_id=?1) ORDER BY julianday(created_at),created_at,execution_id LIMIT 1",[only],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,bool>(3)?))).optional()? else{return Ok(None)};
        let job = decode(&job)?;
        if tx.execute("UPDATE deliveries SET status='delivering',owner_process_id=?,owner_pid=?,owner_started_at=? WHERE execution_id=? AND status='pending'",params![self.process_id,self.pid,self.started,id])?!=1{return Ok(None)}
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        tx.commit()?;
        active.insert(id.clone());
        Ok(Some(DeliveryClaim {
            execution_id: id,
            job,
            content,
            for_failure,
        }))
    }
    pub fn finish(
        &mut self,
        claim: &DeliveryClaim,
        error: Option<&str>,
        suppressed: bool,
    ) -> Result<bool> {
        let error = error
            .filter(|s| !s.is_empty())
            .map(sanitize_persisted_error);
        let state = if error.is_some() {
            "failed"
        } else if suppressed {
            "suppressed"
        } else {
            "delivered"
        };
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n=tx.execute("UPDATE deliveries SET status=?,finished_at=?,error=? WHERE execution_id=? AND status='delivering' AND owner_process_id=? AND owner_pid=?",params![state,utc_iso(now_epoch()),error,claim.execution_id,self.process_id,self.pid])?;
        prune(&tx, MAX_TERMINAL_DELIVERIES)?;
        tx.commit()?;
        Ok(n == 1)
    }
    pub fn recover_abandoned(&mut self) -> Result<Vec<DeliveryEvent>> {
        self.recover_for_job(None)
    }
    pub(super) fn recover_for_job(&mut self, job: Option<&str>) -> Result<Vec<DeliveryEvent>> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut events = vec![];
        {
            let mut stmt=tx.prepare("SELECT execution_id,job_json,for_failure,owner_process_id,owner_pid,owner_started_at FROM deliveries WHERE status='delivering'")?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, u32>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>>>()?;
            for (id, raw, for_failure, owner, pid, start) in rows {
                if let Some(selected) = job {
                    if decode(&raw)?["id"] != selected {
                        continue;
                    }
                }
                let same = owner == self.process_id;
                if if same {
                    ACTIVE
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains(&id)
                } else {
                    owner_live(pid, start)
                } {
                    continue;
                }
                let error = if same {
                    "Gateway finished delivery but could not persist its outcome; send was not retried."
                } else {
                    "Gateway exited during delivery; send outcome is unknown and was not retried."
                };
                if tx.execute("UPDATE deliveries SET status='unknown',finished_at=?,error=? WHERE execution_id=? AND status='delivering'",params![utc_iso(now_epoch()),error,id])?==1{
events.push(DeliveryEvent{job:decode(&raw)?,status:status(&tx,&id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?,for_failure})}
            }
        }
        if job.is_none() {
            prune(&tx, MAX_TERMINAL_DELIVERIES)?;
        }
        tx.commit()?;
        Ok(events)
    }
    pub fn drain(
        &mut self,
        limit: usize,
        only: Option<&str>,
        mut send: impl FnMut(&mut Value, &str, bool) -> Option<String>,
        mut settle: impl FnMut(&mut Self, DeliveryEvent),
    ) -> Result<usize> {
        for event in self.recover_abandoned()? {
            settle(self, event)
        }
        let mut n = 0;
        while n < limit {
            let Some(mut claim) = self.claim_next(only)? else {
                break;
            };
            let error = send(&mut claim.job, &claim.content, claim.for_failure);
            let suppressed = claim.job["_notification_all_targets_suppressed"] == true;
            if self.finish(&claim, error.as_deref(), suppressed)? {
                if let Some(status) = self.get_status(claim.execution_id())? {
                    settle(
                        self,
                        DeliveryEvent {
                            job: claim.job.take(),
                            status,
                            for_failure: claim.for_failure,
                        },
                    );
                }
            }
            n += 1;
        }
        Ok(n)
    }
    fn terminalize_wait_timeout(&mut self, id: &str) -> Result<Option<String>> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("UPDATE deliveries SET status='unknown',finished_at=?,error='timed out while gateway delivery was in progress; outcome is unknown and was not retried' WHERE execution_id=? AND status='delivering'",params![utc_iso(now_epoch()),id])?;
        let row = status(&tx, id)?;
        prune(&tx, MAX_TERMINAL_DELIVERIES)?;
        tx.commit()?;
        Ok(match row {
            Some(r) => r.delivery_error(),
            None => Some("timed out waiting for live gateway delivery".to_owned()),
        })
    }
    pub fn enqueue_and_wait(
        &mut self,
        id: &str,
        job: &Value,
        content: &str,
        options: WaitOptions,
        mut touch: impl FnMut(&str),
    ) -> Result<Option<String>> {
        let queued = self.enqueue(id, job, content, options.for_failure)?;
        if queued.terminal() {
            return Ok(queued.delivery_error());
        }
        let mut next_stamp = Instant::now();
        for (i, budget) in [options.timeout, options.upload_timeout]
            .into_iter()
            .enumerate()
        {
            if i == 1 {
                if budget.is_zero() {
                    break;
                }
                if self.get_status(id)?.is_some_and(|s| s.status == "pending") {
                    return Ok(None);
                }
            }
            let start = Instant::now();
            loop {
                if let Some(row) = self.get_status(id)? {
                    if row.terminal() {
                        return Ok(row.delivery_error());
                    }
                    if row.status == "delivering" && Instant::now() >= next_stamp {
                        next_stamp = Instant::now() + Duration::from_secs(60);
                        touch(id)
                    }
                }
                let left = budget.saturating_sub(start.elapsed());
                if left.is_zero() {
                    break;
                }
                std::thread::sleep(left.min(Duration::from_secs(1)));
            }
        }
        self.terminalize_wait_timeout(id)
    }
}
fn decode(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })
}
#[derive(Clone, Copy, Debug)]
pub struct WaitOptions {
    pub for_failure: bool,
    pub timeout: Duration,
    pub upload_timeout: Duration,
}
impl Default for WaitOptions {
    fn default() -> Self {
        Self {
            for_failure: false,
            timeout: Duration::from_secs(DEFAULT_DELIVERY_WAIT_TIMEOUT_SECONDS),
            upload_timeout: Duration::ZERO,
        }
    }
}
impl WaitOptions {
    pub fn with_uploads(
        mut self,
        target_count: u32,
        filtered_media_timeouts: impl IntoIterator<Item = Duration>,
    ) -> Self {
        self.upload_timeout = filtered_media_timeouts
            .into_iter()
            .fold(Duration::ZERO, Duration::saturating_add)
            .saturating_mul(target_count);
        self
    }
}
crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        id,
    }
    Row {
        error,
    }
}

crate::native::inputs::required! {
    Current {
        status,
    }
    Queued {
        status,
    }
    Row {
        content,
        error,
        execution_id,
        for_failure,
        job,
        job_json,
        owner_pid,
        owner_process_id,
        owner_started_at,
        status,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Queued {
        error,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_job_json remove ["job_json"],
    }
}

crate::native::inputs::assign! {
    Result {
        set_job ["job"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn queue() -> DeliveryQueue {
        DeliveryQueue::from_connection(Connection::open_in_memory().unwrap()).unwrap()
    }
    #[test]
    fn tombstones_block_replay_and_terminal_content_is_removed() {
        let mut q = queue();
        q.enqueue("a", &json!({"id":"private"}), "secret", true)
            .unwrap();
        let claim = q.claim_next(None).unwrap().unwrap();
        assert!(claim.for_failure);
        assert!(q.finish(&claim, None, false).unwrap());
        assert_eq!(
            q.db.query_row("SELECT content FROM deliveries", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            ""
        );
        prune(&q.db, 0).unwrap();
        assert_eq!(
            q.enqueue("a", &json!({}), "retry", false).unwrap().status,
            "delivered"
        );
        assert!(q.claim_next(None).unwrap().is_none());
    }
    #[test]
    fn abandoned_send_is_never_queued_again() {
        let mut q = queue();
        q.enqueue("lost", &json!({"id":"j"}), "text", false)
            .unwrap();
        let claim = q.claim_next(None).unwrap().unwrap();
        assert!(q.recover_abandoned().unwrap().is_empty());
        drop(claim);
        assert!(q.recover_for_job(Some("unrelated")).unwrap().is_empty());
        let events = q.recover_for_job(Some("j")).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].job["id"], "j");
        assert_eq!(events[0].status.status, "unknown");
        assert!(q.claim_next(None).unwrap().is_none());
    }
    #[test]
    fn timeout_preserves_pending_and_fences_in_flight() {
        let mut q = queue();
        let settings = WaitOptions {
            timeout: Duration::ZERO,
            ..Default::default()
        };
        assert!(q
            .enqueue_and_wait("timeout", &json!({}), "x", settings, |_| {})
            .unwrap()
            .is_none());
        let claim = q.claim_next(None).unwrap().unwrap();
        assert!(q
            .enqueue_and_wait("timeout", &json!({}), "x", settings, |_| {})
            .unwrap()
            .is_some());
        assert!(!q.finish(&claim, None, false).unwrap());
    }
    #[test]
    fn suppression_and_persisted_error() {
        let mut q = queue();
        for id in ["suppressed", "failed"] {
            q.enqueue(id, &json!({"id":id}), "x", false).unwrap();
        }
        let n = q
            .drain(
                20,
                None,
                |job, _, _| {
                    if job["id"] == "suppressed" {
                        job["_notification_all_targets_suppressed"] = json!(true);
                        None
                    } else {
                        Some("https://user:secret@example.test".into())
                    }
                },
                |_, _| {},
            )
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(
            q.get_status("suppressed").unwrap().unwrap().status,
            "suppressed"
        );
        assert!(!q
            .get_status("failed")
            .unwrap()
            .unwrap()
            .error
            .unwrap()
            .contains("secret"));
    }
    #[test]
    fn migration_preserves_old_queue() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            &TABLES
                .replace(",'suppressed'", "")
                .replace("for_failure INTEGER NOT NULL DEFAULT 0,", ""),
        )
        .unwrap();
        db.execute("INSERT INTO deliveries(execution_id,job_json,content,status,created_at) VALUES('legacy','{}','x','pending','t')",[]).unwrap();
        let mut q = DeliveryQueue::from_connection(db).unwrap();
        let claim = q.claim_next(None).unwrap().unwrap();
        assert!(!claim.for_failure);
        assert!(q.finish(&claim, None, true).unwrap());
    }
}
