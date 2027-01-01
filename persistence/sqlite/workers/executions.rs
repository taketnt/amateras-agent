//! Receipt-backed operations for a connection with the conversation schema installed.
use super::{
    _context, _executions, _gateway, _lifecycle,
    _receipt::{self, invalid, refuse, WorkerResult, WorkerStore},
    _runtime_workers,
};
use crate::persistence::workers::executions::{
    AdmissionWorkerScope, RegisterOptions, ReserveChildOptions, ReserveForAdmissionOptions,
    WorkerExecutionRecord, WorkerOperation,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// The authority owner must establish its epoch separately.
pub fn ensure_worker_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(r#"
CREATE TABLE IF NOT EXISTS runtime_epoch (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    epoch INTEGER NOT NULL CHECK (epoch > 0),
    instance_id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS session_admissions (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    admission_id TEXT NOT NULL UNIQUE,
    request_id TEXT NOT NULL,
    principal_id TEXT NOT NULL,
    target_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE RESTRICT,
    lineage_json TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    intent TEXT NOT NULL CHECK (intent IN ('queue','steer','redirect')),
    status TEXT NOT NULL CHECK (status IN ('queued','started','unknown','terminal')),
    outcome TEXT,
    owner_epoch INTEGER,
    generation INTEGER,
    transcript_mark INTEGER,

    started_at REAL,
    UNIQUE (principal_id, target_session_id, request_id),
    CHECK (status != 'started' OR (owner_epoch IS NOT NULL AND generation IS NOT NULL))
);
CREATE TABLE IF NOT EXISTS worker_executions (
    execution_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK (kind IN ('cron','child','compute','kanban')),
    owner_epoch INTEGER NOT NULL,
    generation INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('registered','running','unknown','terminal')),
    adoption_digest TEXT NOT NULL,
    last_sequence INTEGER NOT NULL DEFAULT 0 CHECK (last_sequence >= 0)
);
CREATE TABLE IF NOT EXISTS worker_receipts (
    execution_id TEXT NOT NULL REFERENCES worker_executions(execution_id) ON DELETE RESTRICT,
    sequence INTEGER NOT NULL CHECK (sequence > 0),
    payload_digest TEXT NOT NULL,
    result_json TEXT NOT NULL,
    PRIMARY KEY (execution_id, sequence)
);
CREATE TABLE IF NOT EXISTS state_meta (
    key TEXT PRIMARY KEY,
    value TEXT
);
CREATE TABLE IF NOT EXISTS compression_locks (
    session_id TEXT PRIMARY KEY,
    holder TEXT NOT NULL,
    acquired_at REAL NOT NULL,
    expires_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS session_turn_leases (
    conversation_id TEXT PRIMARY KEY,
    holder TEXT NOT NULL,
    acquired_at REAL NOT NULL,
    expires_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS async_delegations (
    delegation_id TEXT PRIMARY KEY,
    origin_session TEXT NOT NULL,
    origin_ui_session_id TEXT NOT NULL DEFAULT '',
    parent_session_id TEXT,
    state TEXT NOT NULL,
    dispatched_at REAL NOT NULL,
    completed_at REAL,
    updated_at REAL NOT NULL,
    event_json TEXT,
    result_json TEXT,
    delivery_state TEXT NOT NULL DEFAULT 'pending',
    delivery_attempts INTEGER NOT NULL DEFAULT 0,
    delivered_at REAL,
    owner_pid INTEGER,
    owner_started_at INTEGER,
    task_json TEXT,

    owner_execution_id TEXT,
    delivery_claim TEXT,
    delivery_claimed_at REAL,
    origin_session_id TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS session_admissions_pending ON session_admissions(target_session_id,status,seq);
CREATE INDEX IF NOT EXISTS idx_worker_executions_session_status ON worker_executions(session_id,status);
CREATE INDEX IF NOT EXISTS idx_worker_executions_open ON worker_executions(status,owner_epoch) WHERE status!='terminal';
"#)
}

pub struct SQLiteWorkerStore;
impl WorkerStore for SQLiteWorkerStore {
    fn readable_ids(&self, db: &Connection, sid: &str) -> WorkerResult<Vec<String>> {
        _runtime_workers::runtime_lineage(db, sid)
    }
    fn session_context(&self, db: &Connection, sid: &str) -> WorkerResult<Value> {
        _context::worker_context(db, sid)
    }
    fn restore_turn_clock(&self, db: &Connection, sid: &str) -> WorkerResult<()> {
        _executions::sync_clock(db, sid)
    }
    fn turn_key(&self, db: &Connection, sid: &str) -> WorkerResult<String> {
        let ids = serde_json::to_string(&_runtime_workers::runtime_lineage(db, sid)?)?;
        let key=db.query_row("SELECT id FROM sessions WHERE id IN (SELECT value FROM json_each(?1)) AND (parent_session_id IS NULL OR parent_session_id NOT IN (SELECT value FROM json_each(?1))) ORDER BY id LIMIT 1",[ids],|r|r.get(0))?;
        Ok(key)
    }
    fn supports_operation(&self, name: &str) -> bool {
        _context::WORKER_CONTEXT_HANDLERS.contains(&name)
            || _lifecycle::WORKER_LIFECYCLE_HANDLERS.contains(&name)
    }
    fn additional_operation(
        &self,
        db: &Connection,
        sid: &str,
        op: &str,
        p: &Value,
    ) -> WorkerResult<Value> {
        if _context::WORKER_CONTEXT_HANDLERS.contains(&op) {
            _context::handle(db, sid, op, p)
        } else {
            _lifecycle::handle(db, sid, op, p)
        }
    }
    fn usage(&self, db: &Connection, sid: &str, p: &Value, aux: bool) -> WorkerResult<()> {
        Ok(crate::persistence::sqlite::conversation::_store::usage::worker_usage(db, sid, p, aux)?)
    }
    fn append(&self, db: &Connection, sid: &str, p: &mut Value) -> WorkerResult<i64> {
        let key = self.turn_key(db, sid)?;
        let busy:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM session_turn_leases WHERE conversation_id=? AND expires_at>? AND holder IS NOT ?)",params![key,_receipt::now(),p["turn_lease_holder"].as_str()],|r|r.get(0))?;
        if busy {
            return Err(refuse("stale_generation"));
        }
        let rows = p["messages"].as_array_mut().ok_or_else(invalid)?;
        let mut seq: i64 =
            db.query_row("SELECT row_count FROM sessions WHERE id=?", [sid], |r| {
                r.get(0)
            })?;
        let count: i64 = db.query_row(
            "SELECT count(*) FROM messages WHERE session_id=?",
            [sid],
            |r| r.get(0),
        )?;
        if count != seq {
            return Err(refuse("stale_generation"));
        }
        let mut added = 0;
        for row in rows {
            if let Some(id) = row["_row_id"].as_i64() {
                let valid: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=? AND rowid=?)",
                    params![sid, id],
                    |r| r.get(0),
                )?;
                if !valid {
                    return Err(refuse("permission_denied"));
                }
                continue;
            }
            if !matches!(row["role"].as_str(), Some("user" | "assistant" | "tool")) {
                return Err(invalid());
            }
            if row["timestamp"].is_null() {
                row["timestamp"] = json!(_receipt::now());
            }
            db.execute(
                "INSERT INTO messages(session_id,seq,body) VALUES(?,?,?)",
                params![sid, seq, row.to_string()],
            )?;
            row["_row_id"] = json!(db.last_insert_rowid());
            seq += 1;
            added += 1;
        }
        if added > 0 {
            db.execute("UPDATE sessions SET row_count=?,revision=revision+1,updated_at=CAST(strftime('%s','now') AS INTEGER) WHERE id=?",params![seq,sid])?;
        }
        Ok(added)
    }
}

pub struct SQLiteWorkerExecutionRepository<'a> {
    db: &'a mut Connection,
    store: &'a dyn WorkerStore,
}
impl<'a> SQLiteWorkerExecutionRepository<'a> {
    pub fn new(db: &'a mut Connection) -> Self {
        Self {
            db,
            store: &SQLiteWorkerStore,
        }
    }
    pub fn with_store(db: &'a mut Connection, store: &'a dyn WorkerStore) -> Self {
        Self { db, store }
    }
    pub fn persist_operation(
        &mut self,
        op: &WorkerOperation,
        name: &str,
        payload: &Value,
    ) -> WorkerResult<Value> {
        _receipt::mutate_worker_execution(self.store, self.db, op, name, payload)
    }
    pub fn register(&mut self, o: &RegisterOptions) -> WorkerResult<WorkerExecutionRecord> {
        _executions::register_worker_execution(self.db, o)
    }
    pub fn adopt(
        &mut self,
        epoch: u64,
        id: &str,
        sid: &str,
        generation: u64,
        secret: &str,
    ) -> WorkerResult<WorkerExecutionRecord> {
        _executions::adopt_worker_execution(self.db, epoch, id, sid, generation, secret)
    }
    pub fn finish(&mut self, op: &WorkerOperation) -> WorkerResult<()> {
        self.persist_operation(op, "execution.finish", &json!({}))?;
        Ok(())
    }
    pub fn reserve_for_admission(
        &mut self,
        o: &ReserveForAdmissionOptions,
    ) -> WorkerResult<AdmissionWorkerScope> {
        _gateway::reserve_admission_worker(self.db, o)
    }
    pub fn reserve_child(
        &mut self,
        op: &WorkerOperation,
        o: &ReserveChildOptions,
    ) -> WorkerResult<Value> {
        _gateway::reserve_child(self.db, op, o)
    }
    pub fn verify_claim(
        &self,
        id: &str,
        sid: &str,
        generation: u64,
        secret: &str,
    ) -> WorkerResult<WorkerExecutionRecord> {
        _gateway::verify_claim(self.db, id, sid, generation, secret)
    }
    pub fn execution_session(&self, id: &str) -> WorkerResult<Option<String>> {
        _gateway::execution_session(self.db, id)
    }
    pub fn has_live_worker(&self) -> WorkerResult<bool> {
        _gateway::has_live_worker(self.db)
    }
    pub fn detached_reservations(&self, epoch: u64) -> WorkerResult<Vec<Value>> {
        _runtime_workers::read_detached_reservations(self.db, epoch)
    }
    pub fn detached_holds(&self, epoch: u64) -> WorkerResult<Vec<Value>> {
        _runtime_workers::read_detached_holds(self.db, epoch)
    }
    pub fn record_hold_stop(
        &mut self,
        epoch: u64,
        id: &str,
        generation: u64,
    ) -> WorkerResult<bool> {
        _runtime_workers::record_hold_stop(self.db, epoch, id, generation)
    }
    pub fn claim_origin(&self, id: &str, sid: &str) -> WorkerResult<String> {
        super::_compression::worker_claim_origin(self.db, id, sid)
    }
    pub fn publication_target(
        &self,
        op: &WorkerOperation,
        name: &str,
        p: &Value,
    ) -> WorkerResult<String> {
        super::_compression::worker_retry_target(self.db, op, name, p)
    }
}

use crate::persistence::{
    authority::admissions::Object,
    core::{errors::PersistenceError, fences::ExecutionGeneration, identity::SessionId},
    sqlite::workers::_receipt::translate,
    workers::{
        executions::WorkerExecutionId,
        receipts::{WorkerReceiptReads, WorkerToolDispatch},
    },
};

impl WorkerReceiptReads for SQLiteWorkerExecutionRepository<'_> {
    fn claim_origin(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
    ) -> Result<SessionId, PersistenceError> {
        self.claim_origin(&execution_id.0, &session_id.0)
            .map(SessionId)
            .map_err(translate)
    }
    fn publication_target(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
        generation: ExecutionGeneration,
        sequence: i64,
        operation: String,
        payload: Object,
    ) -> Result<SessionId, PersistenceError> {
        super::_compression::publication_target(
            self.db,
            &execution_id.0,
            &session_id.0,
            generation.value(),
            sequence,
            &operation,
            &Value::Object(payload),
        )
        .map(SessionId)
        .map_err(translate)
    }
    fn tool_dispatches(
        &self,
        session_id: SessionId,
    ) -> Result<Vec<WorkerToolDispatch>, PersistenceError> {
        _receipt::worker_tool_dispatches(self.db, &session_id.0).map_err(translate)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        child,
        error,
        title_candidate,
    }
}

crate::native::inputs::required! {
    Child {
        execution_id,
        generation,
        session_id,
    }
    Moved {
        parent,
        session_id,
    }
    Public {
        execution_id,
        generation,
        kind,
        last_sequence,
        owner_epoch,
        session_id,
        status,
    }
    Result {
        annotations,
        count,
        refused,
        tool_dispatch,
        value,
        worker_assignment,
    }
    Row {
        dispatched_at,
        execution_id,
        generation,
        sequence,
        session_id,
        tool_call_id,
        tool_name,
    }
    Scope {
        birth,
        epoch,
        execution_id,
        generation,
        pid,
        profile_id,
        session_id,
    }
    View {
        identity,
        lineage,
        readable_ids,
        resume,
        root,
        tip,
        tool_root,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_display_metadata ["display_metadata"],
        set_turn_started_at ["turn_started_at"],
    }
}
