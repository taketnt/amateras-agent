//! Apply an operation and store its replay result in the same SQLite transaction.
use super::_compression::{self, worker_receipt_assignment};
use crate::persistence::{
    authority::vocabulary::admission_fingerprint,
    core::{
        canonical::{canonical_dumps, canonical_json},
        errors::{AuthorityRefusal, PersistenceError},
        fences::ExecutionGeneration,
    },
    workers::{
        executions::{WorkerExecutionId, WorkerOperation},
        receipts::WorkerToolDispatch,
        vocabulary::{
            row_annotations, CHILD_SEPARATOR, RECEIPT_ANNOTATION_PAGE_BYTES,
            RECEIPT_PAYLOAD_MAX_BYTES, RECEIPT_RESULT_MAX_BYTES, WORKER_MESSAGE_FIELDS,
        },
    },
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ANNOTATION_PAGE_PREFIX: &str = "worker-annotations:";
#[derive(Debug)]
pub enum WorkerError {
    Refusal(AuthorityRefusal),
    Database(rusqlite::Error),
    Json(serde_json::Error),
    CooldownRestoreRefused(String),
    Unavailable(&'static str),
}
impl From<rusqlite::Error> for WorkerError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e)
    }
}
impl From<serde_json::Error> for WorkerError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}
impl From<AuthorityRefusal> for WorkerError {
    fn from(e: AuthorityRefusal) -> Self {
        Self::Refusal(e)
    }
}
pub(crate) fn translate(err: WorkerError) -> PersistenceError {
    match err {
        WorkerError::Refusal(r) => r.into(),
        WorkerError::Database(e) => crate::persistence::sqlite::_backend::translate(e),
        WorkerError::Json(e) => PersistenceError::CorruptStoreError(e.to_string()),
        WorkerError::CooldownRestoreRefused(s) => PersistenceError::PermanentStoreError(s),
        WorkerError::Unavailable(s) => PersistenceError::StoreUnavailable(s.into()),
    }
}

pub type WorkerResult<T> = Result<T, WorkerError>;
pub(super) fn refuse(reason: &str) -> WorkerError {
    AuthorityRefusal::new(reason).into()
}
pub(super) fn invalid() -> WorkerError {
    refuse("invalid_params")
}
pub(super) fn text(value: &Value) -> WorkerResult<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= 1024)
        .ok_or_else(invalid)
}
pub(super) fn fields(p: &Value, required: &[&str], optional: &[&str]) -> WorkerResult<()> {
    let obj = p.as_object().ok_or_else(invalid)?;
    if required.iter().any(|k| !obj.contains_key(*k))
        || obj
            .keys()
            .any(|k| !required.contains(&k.as_str()) && !optional.contains(&k.as_str()))
    {
        return Err(invalid());
    }
    Ok(())
}
pub(super) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Services owned by the conversation store. Mutations must use this connection
/// and must not commit. Missing integrations fail closed before recording a receipt.
pub trait WorkerStore {
    fn holder_process_is_dead(&self, _holder: &str) -> bool {
        false
    }
    fn turn_key(&self, _conn: &Connection, _sid: &str) -> WorkerResult<String> {
        Err(WorkerError::Unavailable("turn key"))
    }
    fn readable_ids(&self, _conn: &Connection, _sid: &str) -> WorkerResult<Vec<String>> {
        Err(WorkerError::Unavailable("lineage"))
    }
    fn published_continuation(&self, _conn: &Connection, _sid: &str) -> WorkerResult<bool> {
        Err(WorkerError::Unavailable("continuation"))
    }
    fn restore_turn_clock(&self, _conn: &Connection, _sid: &str) -> WorkerResult<()> {
        Err(WorkerError::Unavailable("turn clock"))
    }
    fn session_context(&self, _conn: &Connection, _sid: &str) -> WorkerResult<Value> {
        Err(WorkerError::Unavailable("context"))
    }
    fn compression_read(
        &self,
        _conn: &Connection,
        _sid: &str,
        _operation: &str,
        _payload: &Value,
    ) -> WorkerResult<Value> {
        Err(WorkerError::Unavailable("compression read"))
    }
    fn append(&self, _conn: &Connection, _sid: &str, _payload: &mut Value) -> WorkerResult<i64> {
        Err(WorkerError::Unavailable("transcript append"))
    }
    fn archive(&self, _conn: &Connection, _sid: &str, _payload: &mut Value) -> WorkerResult<i64> {
        Err(WorkerError::Unavailable("archive"))
    }
    fn publish(&self, _conn: &Connection, _sid: &str, _payload: &mut Value) -> WorkerResult<()> {
        Err(WorkerError::Unavailable("publish"))
    }
    fn usage(
        &self,
        _conn: &Connection,
        _sid: &str,
        _payload: &Value,
        _auxiliary: bool,
    ) -> WorkerResult<()> {
        Err(WorkerError::Unavailable("token usage"))
    }
    fn supports_operation(&self, _name: &str) -> bool {
        false
    }
    fn additional_operation(
        &self,
        _conn: &Connection,
        _sid: &str,
        _operation: &str,
        _payload: &Value,
    ) -> WorkerResult<Value> {
        Err(invalid())
    }
}
pub struct LocalWorkerStore;
impl WorkerStore for LocalWorkerStore {}
fn page_key(id: &str, sequence: i64, page: i64) -> String {
    format!("{ANNOTATION_PAGE_PREFIX}{id}:{sequence}:{page}")
}
pub fn drop_annotation_pages(conn: &Connection, id: &str) -> WorkerResult<()> {
    let prefix = format!("{ANNOTATION_PAGE_PREFIX}{id}:");
    conn.execute(
        "DELETE FROM state_meta WHERE key>=? AND key<?",
        params![prefix, format!("{prefix}\u{10ffff}")],
    )?;
    Ok(())
}
/// Size of Python json.dumps(ensure_ascii=True), with optional separator spaces.
fn encoded_len(v: &Value, spaces: usize) -> usize {
    fn quoted(s: &str) -> usize {
        2 + s
            .chars()
            .map(|c| match c {
                '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
                ' '..='~' => 1,
                _ => 6 * c.len_utf16(),
            })
            .sum::<usize>()
    }
    match v {
        Value::Object(m) => {
            2 + (1 + spaces) * m.len().saturating_sub(1)
                + m.iter()
                    .map(|(k, v)| quoted(k) + 1 + spaces + encoded_len(v, spaces))
                    .sum::<usize>()
        }
        Value::Array(a) => {
            2 + (1 + spaces) * a.len().saturating_sub(1)
                + a.iter().map(|v| encoded_len(v, spaces)).sum::<usize>()
        }
        Value::String(s) => quoted(s),
        _ => canonical_dumps(v).len(),
    }
}
fn split_pages(rows: &[Value]) -> Vec<&[Value]> {
    let (mut start, mut size) = (0, 2);
    let mut pages = vec![];
    for (i, row) in rows.iter().enumerate() {
        let bytes = encoded_len(row, 0) + 1;
        if i > start && size + bytes > RECEIPT_ANNOTATION_PAGE_BYTES {
            pages.push(&rows[start..i]);
            start = i;
            size = 2
        }
        size += bytes
    }
    pages.push(&rows[start..]);
    pages
}
pub fn wire_result<'a>(result: &'a Value, operation: &str) -> std::borrow::Cow<'a, Value> {
    use std::borrow::Cow;
    if operation != "receipt.annotations" {
        if let Some(a) = result["annotations"].as_array() {
            if encoded_len(&result["annotations"], 0) > RECEIPT_ANNOTATION_PAGE_BYTES {
                let mut body: Value = result
                    .as_object()
                    .unwrap()
                    .iter()
                    .filter(|(k, _)| k.as_str() != "annotations")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<serde_json::Map<_, _>>()
                    .into();
                body["annotation_count"] = json!(a.len());
                body["annotation_pages"] = json!(split_pages(a).len());
                return Cow::Owned(body);
            }
        }
    }
    Cow::Borrowed(result)
}
pub fn annotation_page(conn: &Connection, id: &str, p: &Value, cache: bool) -> WorkerResult<Value> {
    fields(p, &["sequence", "page"], &[])?;
    let seq = p["sequence"].as_i64().ok_or_else(invalid)?;
    let page = p["page"].as_i64().ok_or_else(invalid)?;
    let missing = || {
        WorkerError::from(AuthorityRefusal::with_context(
            "not_found",
            Some("page"),
            None,
        ))
    };
    let cached: Option<String> = conn
        .query_row(
            "SELECT value FROM state_meta WHERE key=?",
            [page_key(id, seq, page)],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(s) = cached {
        return Ok(json!({"annotations":serde_json::from_str::<Value>(&s)?}));
    }
    let stored: Option<String> = conn
        .query_row(
            "SELECT result_json FROM worker_receipts WHERE execution_id=? AND sequence=?",
            params![id, seq],
            |r| r.get(0),
        )
        .optional()?;
    let v: Value = serde_json::from_str(&stored.ok_or_else(missing)?)?;
    let pages = split_pages(v["annotations"].as_array().ok_or_else(missing)?);
    let rows = *pages.get(page as usize).ok_or_else(missing)?;
    if cache {
        for (i, part) in pages.into_iter().enumerate() {
            conn.execute(
                "INSERT OR REPLACE INTO state_meta(key,value) VALUES(?,?)",
                params![page_key(id, seq, i as i64), serde_json::to_string(part)?],
            )?;
        }
    }
    Ok(json!({"annotations":rows}))
}
pub(super) fn validate_messages(
    conn: &Connection,
    sid: &str,
    p: &Value,
    allowed: &[&str],
) -> WorkerResult<()> {
    for row in p["messages"].as_array().ok_or_else(invalid)? {
        fields(row, &["role"], allowed)?;
        if !matches!(
            row["role"].as_str(),
            Some("user" | "assistant" | "system" | "tool")
        ) {
            return Err(invalid());
        }
        if let Some(id) = row.get("_row_id") {
            let id = id.as_i64().ok_or_else(invalid)?;
            if !conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE rowid=? AND session_id=?)",
                params![id, sid],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(refuse("permission_denied"));
            }
        }
    }
    Ok(())
}
pub(super) fn append(
    store: &dyn WorkerStore,
    conn: &Connection,
    sid: &str,
    p: &mut Value,
) -> WorkerResult<Value> {
    let count = store.append(conn, sid, p)?;
    Ok(
        json!({"count":count,"annotations":row_annotations(p["messages"].as_array().ok_or_else(invalid)?)}),
    )
}
fn usage(
    store: &dyn WorkerStore,
    conn: &Connection,
    sid: &str,
    p: &Value,
    aux: bool,
) -> WorkerResult<Value> {
    for (k, v) in p.as_object().ok_or_else(invalid)? {
        let valid = match k.as_str() {
            "source" if !aux => true,
            "input_tokens" | "output_tokens" | "reasoning_tokens" | "cache_read_tokens"
            | "cache_write_tokens" | "api_call_count" => v.as_u64().is_some_and(|n| n <= 1 << 53),
            "absolute" if !aux => v.is_boolean(),
            "model" | "task" => {
                v.is_null() || v.as_str().is_some_and(|s| s.chars().count() <= 4096)
            }
            "prompt_cache_clock" if !aux => {
                v.is_null() || v.as_str().is_some_and(|s| s.chars().count() <= 4096)
            }
            _ => false,
        };
        if !valid {
            return Err(invalid());
        }
    }
    let mut payload = p.clone();
    if aux {
        text_task(&payload["task"])?;
        payload
            .as_object_mut()
            .unwrap()
            .entry("api_call_count")
            .or_insert(json!(1));
    } else if !payload["source"].is_string() {
        payload.as_object_mut().unwrap().remove("source");
    }
    store.usage(conn, sid, &payload, aux)?;
    Ok(json!({"value":null}))
}
fn text_task(v: &Value) -> WorkerResult<()> {
    if v.as_str().is_none_or(str::is_empty) {
        return Err(invalid());
    }
    Ok(())
}
pub fn worker_tool_dispatches(
    conn: &Connection,
    sid: &str,
) -> WorkerResult<Vec<WorkerToolDispatch>> {
    let mut stmt=conn.prepare("SELECT r.execution_id,r.sequence,r.result_json,w.generation FROM worker_executions w JOIN worker_receipts r ON r.execution_id=w.execution_id WHERE w.session_id=? AND json_valid(r.result_json) AND json_type(r.result_json,'$.tool_dispatch')='object' ORDER BY r.execution_id,r.sequence")?;
    let mut rows = stmt.query([sid])?;
    let mut result = vec![];
    while let Some(r) = rows.next()? {
        let v: Value = serde_json::from_str(&r.get::<_, String>(2)?)?;
        let d = &v["tool_dispatch"];
        result.push(WorkerToolDispatch {
            execution_id: WorkerExecutionId(r.get(0)?),
            session_id: text(&d["session_id"])?.into(),
            sequence: r.get(1)?,
            generation: ExecutionGeneration::new(r.get(3)?),
            tool_call_id: text(&d["tool_call_id"])?.into(),
            tool_name: text(&d["tool_name"])?.into(),
            dispatched_at: d["dispatched_at"].as_f64().ok_or_else(invalid)?,
        })
    }
    Ok(result)
}
fn compact(conn: &Connection, id: &str) -> WorkerResult<()> {
    drop_annotation_pages(conn, id)?;
    conn.execute("UPDATE worker_receipts SET result_json=? WHERE execution_id=? AND json_valid(result_json) AND (json_type(result_json,'$.messages') IS NOT NULL OR json_type(result_json,'$.session') IS NOT NULL)",params![json!({"retired":true}).to_string(),id])?;
    if id.contains(CHILD_SEPARATOR) {
        conn.execute("UPDATE sessions SET ended_at=?,end_reason='agent_close' WHERE ended_at IS NULL AND id=(SELECT session_id FROM worker_executions WHERE execution_id=?)",params![now(),id])?;
    }
    Ok(())
}
fn compact_terminal_receipts(conn: &Connection, id: &str) -> WorkerResult<()> {
    let mut stmt=conn.prepare("SELECT execution_id FROM worker_executions WHERE execution_id>=? AND execution_id<? AND status!='terminal'")?;
    let children = stmt
        .query_map(
            params![format!("{id}{CHILD_SEPARATOR}"), format!("{id}/child;")],
            |r| r.get::<_, String>(0),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    for child in children {
        conn.execute(
            "UPDATE worker_executions SET status='terminal' WHERE execution_id=?",
            [&child],
        )?;
        compact(conn, &child)?
    }
    compact(conn, id)
}
pub fn mutate_worker_execution(
    store: &dyn WorkerStore,
    conn: &mut Connection,
    op: &WorkerOperation,
    name: &str,
    p: &Value,
) -> WorkerResult<Value> {
    if !matches!(
        name,
        "transcript.append"
            | "receipt.annotations"
            | "execution.finish"
            | "tool.dispatch"
            | "usage.main"
            | "usage.auxiliary"
            | "turn.acquire"
            | "turn.renew"
    ) && !_compression::WORKER_COMPRESSION_HANDLERS.contains(&name)
        && !store.supports_operation(name)
    {
        return Err(invalid());
    }
    apply_worker_receipt(conn, op, name, p, |db, sid, p| match name {
        "receipt.annotations" => annotation_page(db, &op.execution_id.0, p, true),
        "execution.finish" => {
            fields(p, &[], &[])?;
            Ok(json!({"status":"terminal"}))
        }
        "tool.dispatch" => {
            fields(p, &["tool_call_id", "tool_name"], &[])?;
            Ok(
                json!({"tool_dispatch":{"session_id":sid,"tool_call_id":text(&p["tool_call_id"])?,"tool_name":text(&p["tool_name"])?,"dispatched_at":now()}}),
            )
        }
        "usage.main" | "usage.auxiliary" => usage(store, db, sid, p, name == "usage.auxiliary"),
        "transcript.append" => {
            fields(p, &["messages"], &["turn_lease_holder"])?;
            validate_messages(db, sid, p, WORKER_MESSAGE_FIELDS)?;
            if !p["turn_lease_holder"].is_null() {
                text(&p["turn_lease_holder"])?;
            }
            append(store, db, sid, p)
        }
        "turn.acquire" | "turn.renew" => {
            fields(p, &["holder", "ttl_seconds"], &[])?;
            let key = store.turn_key(db, sid)?;
            _compression::lease(store, db, &key, p, name, true)
        }
        _ if _compression::WORKER_COMPRESSION_HANDLERS.contains(&name) => {
            _compression::handle(store, db, sid, name, p)
        }
        _ => store.additional_operation(db, sid, name, p),
    })
}
/// The handler is invoked only for a new, contiguous sequence. Its writes
/// are rolled back if validation or receipt storage fails.
pub fn apply_worker_receipt(
    conn: &mut Connection,
    op: &WorkerOperation,
    name: &str,
    p: &Value,
    handler: impl FnOnce(&Connection, &str, &mut Value) -> WorkerResult<Value>,
) -> WorkerResult<Value> {
    if op.sequence < 1 || name.is_empty() {
        return Err(invalid());
    }
    let encoded = canonical_json(p)?;
    if encoded.len() > RECEIPT_PAYLOAD_MAX_BYTES {
        return Err(invalid());
    }
    drop(encoded);
    let mut payload = p.clone();
    let sid = &op.session_id.0;
    let id = &op.execution_id.0;
    let digest = admission_fingerprint(sid, &json!({"operation":name,"payload":payload}));
    let db = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let epoch: Option<u64> = db
        .query_row(
            "SELECT epoch FROM runtime_epoch WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if epoch != Some(op.epoch.value()) {
        return Err(refuse("stale_epoch"));
    }
    let worker = match worker_receipt_assignment(&db, op, &digest) {
        Ok(row) => row,
        Err(error) => {
            // Never fall back on a failed fence for a live assignment.
            let live: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM worker_executions WHERE execution_id=?)",
                [id],
                |r| r.get(0),
            )?;
            if live {
                return Err(error);
            }
            let key = format!(
                "{}{id}",
                crate::persistence::sqlite::conversation::_store::terminal::WORKER_PREFIX
            );
            let Some(raw) = db
                .query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
            else {
                return Err(error);
            };
            let retired: Value = serde_json::from_str(&raw)?;
            if retired["session_id"] != *sid || retired["execution_id"] != *id {
                return Err(refuse("permission_denied"));
            }
            if retired["owner_epoch"] != op.epoch.value() {
                return Err(refuse("stale_epoch"));
            }
            if retired["generation"] != op.generation.value() || retired["status"] != "terminal" {
                return Err(refuse("stale_generation"));
            }
            let receipt = retired["receipts"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["sequence"] == op.sequence))
                .ok_or_else(|| refuse("stale_generation"))?;
            if receipt["payload_digest"] != digest {
                return Err(refuse("admission_conflict"));
            }
            if name != "execution.finish" || p != &json!({}) {
                return Err(refuse("stale_generation"));
            }
            let body = receipt["result_json"]
                .as_str()
                .ok_or_else(|| refuse("stale_generation"))?;
            return Ok(serde_json::from_str(body)?);
        }
    };
    if worker.owner_epoch != op.epoch.value() {
        return Err(refuse("stale_epoch"));
    }
    let old=db.query_row("SELECT payload_digest,result_json FROM worker_receipts WHERE execution_id=? AND sequence=?",params![id,op.sequence],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?;
    if let Some((hash, body)) = old {
        if hash != digest {
            return Err(refuse("admission_conflict"));
        }
        let stored: Value = serde_json::from_str(&body)?;
        if stored == json!({"retired":true}) {
            return Err(refuse("stale_generation"));
        }
        return if name == "receipt.annotations" {
            annotation_page(&db, id, p, false)
        } else {
            Ok(stored)
        };
    }
    if !matches!(worker.status.as_str(), "registered" | "running") {
        return Err(refuse("stale_generation"));
    }
    if worker.last_sequence.checked_add(1) != Some(op.sequence) {
        return Err(invalid());
    }
    let changes: i64 = db.query_row("SELECT total_changes()", [], |r| r.get(0))?;
    let result = handler(&db, sid, &mut payload)?;
    let finish = name == "execution.finish";
    let changed = finish
        || (name != "receipt.annotations"
            && changes != db.query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0))?);
    let bytes = encoded_len(&wire_result(&result, name), 1);
    if bytes > RECEIPT_RESULT_MAX_BYTES {
        return Err(AuthorityRefusal::with_context(
            "receipt_result_too_large",
            Some("result"),
            Some(&format!("{name} reply {bytes} bytes")),
        )
        .into());
    }
    let stored = if name == "receipt.annotations" {
        json!({"annotation_page":p}).to_string()
    } else {
        drop_annotation_pages(&db, id)?;
        serde_json::to_string(&result)?
    };
    db.execute("INSERT INTO worker_receipts(execution_id,sequence,payload_digest,result_json) VALUES(?,?,?,?)",params![id,op.sequence,digest,stored])?;
    db.execute(
        "UPDATE worker_executions SET last_sequence=?,status=? WHERE execution_id=?",
        params![op.sequence, if finish { "terminal" } else { "running" }, id],
    )?;
    if changed {
        db.execute(
            "UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
            [sid],
        )?;
    }
    if finish {
        compact_terminal_receipts(&db, id)?
    }
    // Decode the first reply just like a replay, including floating-point timestamps.
    let result = if name == "receipt.annotations" {
        result
    } else {
        drop(result);
        serde_json::from_str(&stored)?
    };
    db.commit()?;
    Ok(result)
}
crate::native::inputs::fields! {
    Msg {
        role,
    }
    Payload {
        prompt_cache_clock,
        source,
        task,
        ttl_seconds => 300,
        turn_lease_holder,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        annotations,
    }
}

crate::native::inputs::required! {
    Old {
        payload_digest,
        result_json,
    }
    Payload {
        holder,
        messages,
        page,
        prompt_cache_clock,
        sequence,
        tool_call_id,
    }
    Row {
        last_sequence,
        owner_epoch,
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        row_id ["_row_id"],
    }
    Payload {
        messages ["messages"],
    }
}

crate::native::inputs::checks! {
    Payload {
        has_task ["task"] truthy,
        prompt_cache_clock_is_not_null ["prompt_cache_clock"] ne => null,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::persistence::core::fences::AuthorityEpoch;
    pub fn setup() -> (Connection, WorkerOperation) {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE runtime_epoch(singleton INTEGER,epoch INTEGER);
INSERT INTO runtime_epoch VALUES(1,2);
CREATE TABLE sessions(id TEXT PRIMARY KEY,runtime_revision INTEGER DEFAULT 0,runtime_generation INTEGER DEFAULT 0,
ended_at REAL,end_reason TEXT,compression_failure_cooldown_until REAL,compression_failure_error TEXT,compression_fallback_streak INTEGER);
INSERT INTO sessions(id,runtime_generation) VALUES('s',3);
CREATE TABLE worker_executions(execution_id TEXT PRIMARY KEY,session_id TEXT,generation INTEGER,owner_epoch INTEGER,status TEXT,last_sequence INTEGER);
INSERT INTO worker_executions VALUES('w','s',3,2,'registered',0);
CREATE TABLE worker_receipts(execution_id TEXT,sequence INTEGER,payload_digest TEXT,result_json TEXT,PRIMARY KEY(execution_id,sequence));
CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,active INTEGER);
CREATE TABLE session_admissions(generation INTEGER,owner_epoch INTEGER,lineage_json TEXT,status TEXT);
CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT);
CREATE TABLE compression_locks(session_id TEXT PRIMARY KEY,holder TEXT,acquired_at REAL,expires_at REAL);").unwrap();
        (
            db,
            WorkerOperation {
                epoch: AuthorityEpoch::new(2),
                execution_id: WorkerExecutionId("w".into()),
                session_id: "s".into(),
                generation: ExecutionGeneration::new(3),
                sequence: 1,
            },
        )
    }
    pub fn denied<T>(r: WorkerResult<T>, reason: &str) {
        assert!(matches!(r,Err(WorkerError::Refusal(e)) if e.reason==reason))
    }
    #[test]
    fn replay_and_ownership_checks() {
        let (mut db, mut op) = setup();
        let p = json!({"tool_call_id":"id","tool_name":"search"});
        let run = |db: &mut Connection, op: &WorkerOperation, p: &Value| {
            mutate_worker_execution(&LocalWorkerStore, db, op, "tool.dispatch", p)
        };
        let answer = run(&mut db, &op, &p).unwrap();
        assert_eq!(run(&mut db, &op, &p).unwrap(), answer);
        assert_eq!(worker_tool_dispatches(&db, "s").unwrap().len(), 1);
        denied(run(&mut db, &op, &json!({})), "admission_conflict");
        op.sequence = 3;
        denied(run(&mut db, &op, &p), "invalid_params");
        op.sequence = 1;
        op.epoch = AuthorityEpoch::new(1);
        denied(run(&mut db, &op, &p), "stale_epoch");
        op.epoch = AuthorityEpoch::new(2);
        op.generation = ExecutionGeneration::new(4);
        denied(run(&mut db, &op, &p), "stale_generation");
    }
    #[test]
    fn rollback_on_failed_handler_and_finish_retirement() {
        let (mut db, mut op) = setup();
        let result = apply_worker_receipt(&mut db, &op, "write", &json!({}), |conn, _, _| {
            conn.execute("INSERT INTO messages VALUES(1,'s',1)", [])?;
            Err(invalid())
        });
        denied(result, "invalid_params");
        assert_eq!(
            db.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        apply_worker_receipt(&mut db, &op, "read", &json!({}), |_, _, _| {
            Ok(json!({"messages":["private"]}))
        })
        .unwrap();
        op.sequence = 2;
        for _ in 0..2 {
            mutate_worker_execution(
                &LocalWorkerStore,
                &mut db,
                &op,
                "execution.finish",
                &json!({}),
            )
            .unwrap();
        }
        op.sequence = 1;
        denied(
            apply_worker_receipt(&mut db, &op, "read", &json!({}), |_, _, _| unreachable!()),
            "stale_generation",
        );
        assert_eq!(
            db.query_row("SELECT runtime_revision FROM sessions", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    #[test]
    fn paged_replay_restores_cache_from_full_receipt() {
        let (mut db, mut op) = setup();
        let annotations = json!([{"_row_id":4}]);
        apply_worker_receipt(&mut db, &op, "write", &json!({}), |_, _, _| {
            Ok(json!({"annotations":annotations}))
        })
        .unwrap();
        op.sequence = 2;
        let payload = json!({"sequence":1,"page":0});
        for _ in 0..2 {
            let page = mutate_worker_execution(
                &LocalWorkerStore,
                &mut db,
                &op,
                "receipt.annotations",
                &payload,
            )
            .unwrap();
            assert_eq!(page["annotations"], annotations);
            drop_annotation_pages(&db, "w").unwrap();
        }
        denied(
            annotation_page(&db, "w", &json!({"sequence":1,"page":-1}), false),
            "not_found",
        );
        let big = json!({"annotations":["日".repeat(700000),1]});
        assert_eq!(wire_result(&big, "write")["annotation_pages"], 2);
        assert_eq!(wire_result(&big, "receipt.annotations").as_ref(), &big);
    }
    #[test]
    fn invalid_usage_and_cross_session_row_do_not_advance_sequence() {
        let (mut db, op) = setup();
        db.execute("INSERT INTO messages VALUES(7,'other',1)", [])
            .unwrap();
        denied(
            mutate_worker_execution(
                &LocalWorkerStore,
                &mut db,
                &op,
                "transcript.append",
                &json!({"messages":[{"role":"user","_row_id":7}]}),
            ),
            "permission_denied",
        );
        for value in [json!(-1), json!(true), json!(9007199254740993u64)] {
            denied(
                mutate_worker_execution(
                    &LocalWorkerStore,
                    &mut db,
                    &op,
                    "usage.main",
                    &json!({"input_tokens":value}),
                ),
                "invalid_params",
            );
        }
        assert_eq!(
            db.query_row("SELECT last_sequence FROM worker_executions", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}
