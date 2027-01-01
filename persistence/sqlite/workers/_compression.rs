//! Compression operations executed inside a worker receipt transaction.
use super::_receipt::{
    append, fields, invalid, now, refuse, text, validate_messages, WorkerError, WorkerResult,
    WorkerStore,
};
use crate::persistence::{
    authority::vocabulary::admission_fingerprint,
    conversation::sessions::parse_model_config,
    workers::{
        executions::WorkerOperation,
        vocabulary::{row_annotations, HANDOFF_MESSAGE_FIELDS, SIDECAR_KEYS},
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
pub const WORKER_COMPRESSION_HANDLERS: &[&str] = &[
    "turn.cleanup",
    "compression.append",
    "compression.reopen",
    "compression.cleanup",
    "compression.watermark",
    "compression.archive",
    "compression.publish",
    "compression.context",
    "compression.lineage",
    "compression.boundary",
    "compression.history",
    "compression.lock.acquire",
    "compression.lock.renew",
    "compression.lock.holder",
    "compression.cooldown.record",
    "compression.cooldown.restore",
    "compression.cooldown.clear",
    "compression.fallback",
    "compression.ineffective",
    "compression.recovery",
];
pub struct Assignment {
    pub session_id: String,
    pub owner_epoch: u64,
    pub generation: u64,
    pub status: String,
    pub last_sequence: i64,
}
pub fn worker_receipt_assignment(
    db: &Connection,
    op: &WorkerOperation,
    digest: &str,
) -> WorkerResult<Assignment> {
    receipt_assignment(
        db,
        &op.execution_id.0,
        &op.session_id.0,
        op.generation.value(),
        op.sequence,
        digest,
    )
}
fn receipt_assignment(
    db: &Connection,
    id: &str,
    sid: &str,
    expected_generation: u64,
    sequence: i64,
    digest: &str,
) -> WorkerResult<Assignment> {
    let row=db.query_row("SELECT session_id,owner_epoch,generation,status,last_sequence FROM worker_executions WHERE execution_id=?",[id],|r|Ok(Assignment{session_id:r.get(0)?,owner_epoch:r.get(1)?,generation:r.get(2)?,status:r.get(3)?,last_sequence:r.get(4)?})).optional()?.ok_or_else(||refuse("not_found"))?;
    if row.session_id != sid {
        let parent:Option<String>=db.query_row("SELECT json_extract(result_json,'$.worker_assignment.parent') FROM worker_receipts WHERE execution_id=? AND sequence=? AND payload_digest=?",params![id,sequence,digest],|r|r.get(0)).optional()?.flatten();
        if parent.as_deref() != Some(sid) {
            return Err(refuse("permission_denied"));
        }
    }
    let generation: u64 = db
        .query_row(
            "SELECT runtime_generation FROM sessions WHERE id=?",
            [&row.session_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| refuse("not_found"))?;
    if row.generation != expected_generation || generation != row.generation {
        return Err(refuse("stale_generation"));
    }
    Ok(row)
}
pub fn worker_claim_origin(db: &Connection, id: &str, sid: &str) -> WorkerResult<String> {
    Ok(db.query_row("SELECT json_extract(result_json,'$.worker_assignment.parent') FROM worker_receipts WHERE execution_id=? AND json_extract(result_json,'$.worker_assignment.parent') IS NOT NULL ORDER BY sequence LIMIT 1",[id],|r|r.get(0)).optional()?.unwrap_or_else(||sid.to_owned()))
}
pub fn worker_retry_target(
    db: &Connection,
    op: &WorkerOperation,
    operation: &str,
    p: &Value,
) -> WorkerResult<String> {
    publication_target(
        db,
        &op.execution_id.0,
        &op.session_id.0,
        op.generation.value(),
        op.sequence,
        operation,
        p,
    )
}
pub(crate) fn publication_target(
    db: &Connection,
    id: &str,
    sid: &str,
    generation: u64,
    sequence: i64,
    operation: &str,
    p: &Value,
) -> WorkerResult<String> {
    if operation != "compression.publish" {
        return Ok(sid.to_owned());
    }
    let digest = admission_fingerprint(sid, &json!({"operation":operation,"payload":p}));
    Ok(receipt_assignment(db, id, sid, generation, sequence, &digest)?.session_id)
}
fn ttl(v: &Value) -> WorkerResult<f64> {
    v.as_f64()
        .filter(|t| (0.1..=3600.).contains(t))
        .ok_or_else(invalid)
}
pub(super) fn lease(
    store: &dyn WorkerStore,
    db: &Connection,
    key: &str,
    p: &Value,
    name: &str,
    turn: bool,
) -> WorkerResult<Value> {
    let at = now();
    if name == "compression.lock.holder" {
        fields(p, &[], &[])?;
        let holder: Option<String> = db
            .query_row(
                "SELECT holder FROM compression_locks WHERE session_id=? AND expires_at>?",
                params![key, at],
                |r| r.get(0),
            )
            .optional()?;
        return Ok(json!({"value":holder}));
    }
    fields(p, &["holder"], &["ttl_seconds"])?;
    let holder = text(&p["holder"])?;
    let until = at + p.get("ttl_seconds").map(ttl).transpose()?.unwrap_or(300.);
    let (table, col) = if turn {
        ("session_turn_leases", "conversation_id")
    } else {
        ("compression_locks", "session_id")
    };
    if name.ends_with(".renew") {
        let n = db.execute(
            &format!("UPDATE {table} SET expires_at=? WHERE {col}=? AND holder=?"),
            params![until, key, holder],
        )?;
        return Ok(json!({"value":n>0}));
    }
    let prev = db
        .query_row(
            &format!("SELECT holder,expires_at FROM {table} WHERE {col}=?"),
            [key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)),
        )
        .optional()?;
    if let Some((owner, expires)) = prev {
        if expires < at || (turn && expires == at) || store.holder_process_is_dead(&owner) {
            db.execute(
                &format!("DELETE FROM {table} WHERE {col}=? AND holder=?"),
                params![key, owner],
            )?;
        }
    }
    db.execute(
        &format!(
            "INSERT OR IGNORE INTO {table} ({col},holder,acquired_at,expires_at) VALUES(?,?,?,?)"
        ),
        params![key, holder, at, until],
    )?;
    let owner: Option<String> = db
        .query_row(
            &format!("SELECT holder FROM {table} WHERE {col}=?"),
            [key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json!({"value":owner.as_deref()==Some(holder)}))
}
fn cooldown(db: &Connection, sid: &str, name: &str, p: &Value) -> WorkerResult<Value> {
    let record = name == "compression.cooldown.record";
    let snapshot = match name {
        "compression.cooldown.clear" => {
            fields(p, &[], &[])?;
            &Value::Null
        }
        "compression.cooldown.restore" => {
            fields(p, &["snapshot"], &[])?;
            let s = &p["snapshot"];
            fields(s, &["session_exists", "cooldown_until", "error"], &[])?;
            if !s["session_exists"].as_bool().ok_or_else(invalid)? {
                return Err(WorkerError::CooldownRestoreRefused(sid.into()));
            }
            s
        }
        _ => {
            fields(p, &["cooldown_until", "error"], &[])?;
            p
        }
    };
    let deadline = &snapshot["cooldown_until"];
    let error = &snapshot["error"];
    if (!deadline.is_number() && (record || !deadline.is_null()))
        || (!error.is_string() && !error.is_null())
    {
        return Err(invalid());
    }
    let deadline = deadline.as_f64();
    let error = error.as_str();
    if record {
        db.execute("UPDATE sessions SET compression_failure_cooldown_until=CASE WHEN compression_failure_cooldown_until>?1 THEN compression_failure_cooldown_until ELSE ?1 END,compression_failure_error=?2 WHERE id=?3",params![deadline,error,sid])?;
    } else {
        db.execute("UPDATE sessions SET compression_failure_cooldown_until=?,compression_failure_error=? WHERE id=?",params![deadline,error,sid])?;
        let actual=db.query_row("SELECT compression_failure_cooldown_until,compression_failure_error FROM sessions WHERE id=?",[sid],|r|Ok((r.get::<_,Option<f64>>(0)?,r.get::<_,Option<String>>(1)?))).optional()?;
        if actual != Some((deadline, error.map(str::to_owned))) {
            return Err(WorkerError::CooldownRestoreRefused(sid.into()));
        }
    }
    Ok(json!({"value":null}))
}
fn counter(db: &Connection, sid: &str, name: &str, p: &Value) -> WorkerResult<Value> {
    fields(p, &["value"], &[])?;
    let v = &p["value"];
    if name == "compression.recovery" {
        if !v.is_number() && !v.is_null() {
            return Err(invalid());
        }
        db.execute(
            "UPDATE sessions SET compression_recovery_deadline=? WHERE id=?",
            params![v.as_f64(), sid],
        )?;
    } else {
        let value = v.as_i64().filter(|n| *n >= 0).ok_or_else(invalid)?;
        let sql = if name == "compression.fallback" {
            "UPDATE sessions SET compression_fallback_streak=? WHERE id=?"
        } else {
            "UPDATE sessions SET compression_ineffective_count=? WHERE id=?"
        };
        db.execute(sql, params![value, sid])?;
    }
    Ok(json!({"value":null}))
}
pub fn reopen_on_connection(
    store: &dyn WorkerStore,
    db: &Connection,
    sid: &str,
) -> WorkerResult<bool> {
    let ended:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND ended_at IS NOT NULL AND end_reason='compression')",[sid],|r|r.get(0))?;
    if !ended || store.published_continuation(db, sid)? {
        return Ok(false);
    }
    let lock = db
        .query_row(
            "SELECT holder,expires_at FROM compression_locks WHERE session_id=?",
            [sid],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?)),
        )
        .optional()?;
    if let Some((holder, expires)) = lock {
        if expires.is_none_or(|x| x >= now())
            || db.execute(
                "DELETE FROM compression_locks WHERE session_id=? AND holder=? AND expires_at=?",
                params![sid, holder, expires],
            )? != 1
        {
            return Ok(false);
        }
    }
    let rows=db.execute("UPDATE sessions SET ended_at=NULL,end_reason=NULL WHERE id=? AND ended_at IS NOT NULL AND end_reason='compression'",[sid])?;
    store.restore_turn_clock(db, sid)?;
    Ok(rows == 1)
}
fn authorize(
    store: &dyn WorkerStore,
    db: &Connection,
    sid: &str,
    target: &str,
) -> WorkerResult<Vec<String>> {
    let allowed = store.readable_ids(db, sid)?;
    if !allowed.iter().any(|id| id == target) {
        return Err(refuse("permission_denied"));
    }
    Ok(allowed)
}
fn cleanup(
    store: &dyn WorkerStore,
    db: &Connection,
    sid: &str,
    name: &str,
    p: &Value,
) -> WorkerResult<Value> {
    fields(p, &["target", "holder"], &[])?;
    let target = text(&p["target"])?;
    let holder = text(&p["holder"])?;
    authorize(store, db, sid, target)?;
    let key = store.turn_key(db, sid)?;
    if key != store.turn_key(db, target)? {
        return Err(refuse("permission_denied"));
    }
    if name == "turn.cleanup" {
        db.execute(
            "DELETE FROM session_turn_leases WHERE conversation_id=? AND holder=?",
            params![key, holder],
        )?;
        Ok(json!({"released":true}))
    } else {
        db.execute(
            "DELETE FROM compression_locks WHERE session_id=? AND holder=?",
            params![target, holder],
        )?;
        Ok(json!({"value":null}))
    }
}
fn read(
    store: &dyn WorkerStore,
    db: &Connection,
    sid: &str,
    name: &str,
    p: &Value,
) -> WorkerResult<Value> {
    if name == "compression.boundary" {
        fields(p, &["session_key", "source"], &[])?;
        let row = store.session_context(db, sid)?;
        if row["session_key"] != p["session_key"] || row["source"] != p["source"] {
            return Err(refuse("permission_denied"));
        }
        return store.compression_read(db, sid, name, p);
    }
    if name == "compression.history" {
        let keys = [
            "target",
            "include_ancestors",
            "include_inactive",
            "repair_alternation",
            "include_row_ids",
            "include_compacted",
        ];
        fields(p, &keys, &[])?;
        if keys[1..].iter().any(|k| !p[*k].is_boolean()) {
            return Err(invalid());
        }
    } else {
        fields(p, &["target"], &[])?
    }
    let target = text(&p["target"])?;
    let allowed = authorize(store, db, sid, target)?;
    if name == "compression.context" {
        return Ok(json!({"session":store.session_context(db,target)?}));
    }
    let mut result = store.compression_read(db, target, name, p)?;
    if name == "compression.lineage" {
        result
            .as_object_mut()
            .ok_or_else(invalid)?
            .insert("readable_ids".into(), json!(allowed));
    }
    Ok(result)
}
fn handoff(db: &Connection, sid: &str, p: &Value) -> WorkerResult<()> {
    validate_messages(db, sid, p, HANDOFF_MESSAGE_FIELDS)?;
    for k in ["watermark", "watermark_ceiling"] {
        if !p[k].is_null() && p[k].as_i64().is_none_or(|n| n < 0) {
            return Err(invalid());
        }
    }
    for k in ["covered_ids", "excluded_tail_ids"] {
        if !p[k].is_null()
            && p[k]
                .as_array()
                .is_none_or(|a| a.iter().any(|i| i.as_i64().is_none_or(|n| n <= 0)))
        {
            return Err(invalid());
        }
    }
    if !p["system_prompt"].is_null() && !p["system_prompt"].is_string() {
        return Err(invalid());
    }
    Ok(())
}
fn archive(
    store: &dyn WorkerStore,
    db: &Connection,
    sid: &str,
    p: &mut Value,
) -> WorkerResult<Value> {
    fields(
        p,
        &[
            "messages",
            "model_config_patch",
            "watermark",
            "lock_holder",
            "tail_count",
        ],
        &[
            "carried_messages",
            "covered_ids",
            "unresolved_held",
            "held_for_cas",
            "system_prompt",
        ],
    )?;
    handoff(db, sid, p)?;
    if p["carried_messages"].is_null() {
        p["carried_messages"] = json!([])
    }
    for k in ["carried_messages", "unresolved_held", "held_for_cas"] {
        if !p[k].is_null()
            && p[k]
                .as_array()
                .is_none_or(|a| a.iter().any(|v| !v.is_object()))
        {
            return Err(invalid());
        }
    }
    if !p["lock_holder"].is_null() {
        text(&p["lock_holder"])?;
    }
    let patch = &p["model_config_patch"];
    if !patch.is_null()
        && patch
            .as_object()
            .is_none_or(|m| m.keys().any(|k| !SIDECAR_KEYS.contains(&k.as_str())))
    {
        return Err(invalid());
    }
    if p["tail_count"].as_i64().is_none_or(|n| n < 0) {
        return Err(invalid());
    }
    let count = store.archive(db, sid, p)?;
    Ok(
        json!({"value":count,"annotations":row_annotations(p["messages"].as_array().ok_or_else(invalid)?)}),
    )
}
fn migrate_rotation_automation(db: &Connection, parent: &str, child: &str) -> WorkerResult<()> {
    let meta = |k: &str| {
        db.query_row("SELECT value FROM state_meta WHERE key=?", [k], |r| {
            r.get::<_, String>(0)
        })
        .optional()
    };
    for family in ["goal", "heartbeat", "loop"] {
        let old = format!("{family}:{parent}");
        let new = format!("{family}:{child}");
        let Some(raw) = meta(&old)? else { continue };
        let Ok(mut data) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if !data.is_object() || data["status"] == "cleared" {
            continue;
        }
        if let Some(prior) = meta(&new)? {
            if family != "heartbeat"
                || !serde_json::from_str::<Value>(&prior).is_ok_and(|v| v["status"] == "cleared")
            {
                continue;
            }
        }
        data["status"] = json!("cleared");
        db.execute(
            "INSERT OR REPLACE INTO state_meta(key,value) VALUES(?,?),(?,?)",
            params![new, raw, old, data.to_string()],
        )?;
    }
    Ok(())
}
fn publish(
    store: &dyn WorkerStore,
    db: &Connection,
    sid: &str,
    p: &mut Value,
) -> WorkerResult<Value> {
    fields(
        p,
        &[
            "child_session_id",
            "source",
            "messages",
            "model",
            "model_config",
            "system_prompt",
            "cwd",
            "profile_name",
            "compression_lock_holder",
            "require_compression_lease",
            "require_lease_refresh",
            "lease_ttl_seconds",
            "watermark",
            "watermark_ceiling",
        ],
        &["excluded_tail_ids", "excluded_tail_uids"],
    )?;
    let child = text(&p["child_session_id"])?.to_owned();
    text(&p["compression_lock_holder"])?;
    handoff(db, sid, p)?;
    let ids = &p["excluded_tail_uids"];
    if !ids.is_null()
        && ids
            .as_array()
            .is_none_or(|a| a.iter().any(|v| v.as_str().is_none_or(str::is_empty)))
    {
        return Err(invalid());
    }
    if p["require_compression_lease"] != true || !p["require_lease_refresh"].is_boolean() {
        return Err(invalid());
    }
    ttl(&p["lease_ttl_seconds"])?;
    let parent = store.session_context(db, sid)?;
    for k in ["source", "cwd", "profile_name"] {
        if !p[k].is_null() && p[k] != parent[k] {
            return Err(refuse("permission_denied"));
        }
    }
    if !p["model"].is_null() && !p["model"].is_string() {
        return Err(invalid());
    }
    if p["model_config"].is_null() {
        p["model_config"] = json!({})
    }
    let cfg = p["model_config"].as_object_mut().ok_or_else(invalid)?;
    let prior = parse_model_config(&parent["model_config"]);
    for key in ["_branched_from", "_delegate_from", "_reset_from"] {
        if cfg
            .get(key)
            .is_some_and(|v| v != prior.get(key).unwrap_or(&Value::Null))
        {
            return Err(refuse("permission_denied"));
        }
        if let Some(value) = prior.get(key) {
            cfg.insert(key.into(), value.clone());
        }
    }
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
        [&child],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(refuse("permission_denied"));
    }
    let (worker,generation,epoch)=db.query_row("SELECT execution_id,generation,owner_epoch FROM worker_executions WHERE session_id=? AND status IN ('registered','running')",[sid],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))).optional()?.ok_or_else(||refuse("stale_generation"))?;
    store.publish(db, sid, p)?;
    migrate_rotation_automation(db, sid, &child)?;
    if db.execute(
        "UPDATE sessions SET runtime_generation=? WHERE id=?",
        params![generation, child],
    )? != 1
    {
        return Err(refuse("not_found"));
    }
    db.execute(
        "UPDATE worker_executions SET session_id=? WHERE execution_id=?",
        params![child, worker],
    )?;
    db.execute("UPDATE session_admissions SET lineage_json=json_insert(lineage_json,'$[#]',?) WHERE json_extract(lineage_json,'$[#-1]')=? AND generation=? AND owner_epoch=? AND status IN ('started','unknown')",params![child,sid,generation,epoch])?;
    Ok(
        json!({"value":null,"worker_assignment":{"parent":sid,"session_id":child},"annotations":row_annotations(p["messages"].as_array().ok_or_else(invalid)?)}),
    )
}
pub(super) fn handle(
    store: &dyn WorkerStore,
    db: &Connection,
    sid: &str,
    name: &str,
    p: &mut Value,
) -> WorkerResult<Value> {
    match name {
        "compression.watermark" => {
            fields(p, &[], &[])?;
            let legacy: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='active')",
                [],
                |r| r.get(0),
            )?;
            let n: i64 = db.query_row(
                if legacy{"SELECT COALESCE(MAX(rowid),0) FROM messages WHERE session_id=? AND active=1"}else{"SELECT COALESCE(MAX(rowid),0) FROM messages WHERE session_id=? AND coalesce(json_extract(body,'$.active'),1)=1"},
                [sid],
                |r| r.get(0),
            )?;
            Ok(json!({"value":n}))
        }
        "compression.lock.acquire" | "compression.lock.renew" | "compression.lock.holder" => {
            lease(store, db, sid, p, name, false)
        }
        "compression.cooldown.record"
        | "compression.cooldown.restore"
        | "compression.cooldown.clear" => cooldown(db, sid, name, p),
        "compression.fallback" | "compression.ineffective" | "compression.recovery" => {
            counter(db, sid, name, p)
        }
        "compression.reopen" => {
            fields(p, &[], &[])?;
            Ok(json!({"value":reopen_on_connection(store,db,sid)?}))
        }
        "turn.cleanup" | "compression.cleanup" => cleanup(store, db, sid, name, p),
        "compression.context"
        | "compression.lineage"
        | "compression.boundary"
        | "compression.history" => read(store, db, sid, name, p),
        "compression.publish" => publish(store, db, sid, p),
        "compression.archive" => archive(store, db, sid, p),
        "compression.append" => {
            fields(
                p,
                &[
                    "messages",
                    "compression_lock_holder",
                    "turn_lease_holder",
                    "turn_lease_ttl_seconds",
                ],
                &[],
            )?;
            handoff(db, sid, p)?;
            for key in ["compression_lock_holder", "turn_lease_holder"] {
                if !p[key].is_null() {
                    text(&p[key])?;
                }
            }
            ttl(&p["turn_lease_ttl_seconds"])?;
            append(store, db, sid, p)
        }
        _ => Err(invalid()),
    }
}
crate::native::inputs::fields! {
    Msg {
        role,
    }
    Params {
        operation,
    }
    Payload {
        carried_messages || [],
        covered_ids,
        excluded_tail_ids,
        excluded_tail_uids,
        held_for_cas,
        system_prompt,
        ttl_seconds => 300.0,
        unresolved_held,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        status || "active",
    }
}

crate::native::inputs::required! {
    Assignment {
        parent,
    }
    Current {
        session_id,
    }
    LockRow {
        expires_at,
    }
    Params {
        execution_id,
        generation,
        operation,
        payload,
        sequence,
        session_id,
    }
    Parent {
        model_config,
    }
    Payload {
        child_session_id,
        compression_lock_holder,
        cooldown_until,
        cwd,
        error,
        holder,
        include_ancestors,
        include_compacted,
        include_inactive,
        include_row_ids,
        lease_ttl_seconds,
        lock_holder,
        messages,
        model,
        model_config,
        model_config_patch,
        profile_name,
        repair_alternation,
        require_compression_lease,
        require_lease_refresh,
        session_key,
        snapshot,
        source,
        system_prompt,
        tail_count,
        target,
        turn_lease_ttl_seconds,
        value,
        watermark,
        watermark_ceiling,
    }
    Receipt {
        payload_digest,
        result_json,
    }
    Row {
        session_id,
        session_key,
        source,
    }
    Snapshot {
        cooldown_until,
        error,
        session_exists,
    }
    Worker {
        execution_id,
        generation,
        owner_epoch,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        row_id ["_row_id"],
    }
}

crate::native::inputs::checks! {
    Params {
        operation_is_not_compression_publish ["operation"] ne => "compression.publish",
    }
}

#[cfg(test)]
mod tests {
    use super::super::_receipt::{
        mutate_worker_execution,
        tests::{denied, setup},
        LocalWorkerStore,
    };
    use super::*;
    use crate::persistence::workers::compaction::WorkerCompressionPublication;
    struct Store;
    impl WorkerStore for Store {
        fn published_continuation(&self, _: &Connection, _: &str) -> WorkerResult<bool> {
            Ok(false)
        }
        fn restore_turn_clock(&self, _: &Connection, _: &str) -> WorkerResult<()> {
            Ok(())
        }
        fn session_context(&self, _: &Connection, _: &str) -> WorkerResult<Value> {
            Ok(json!({"source":"tool","model_config":{"_reset_from":"original"}}))
        }
        fn publish(&self, db: &Connection, _: &str, p: &mut Value) -> WorkerResult<()> {
            assert_eq!(p["model_config"]["_reset_from"], "original");
            db.execute(
                "INSERT INTO sessions(id) VALUES(?)",
                [text(&p["child_session_id"])?],
            )?;
            Ok(())
        }
    }
    #[test]
    fn claim_reassign_and_replay_parent_receipt() {
        let (mut db, op) = setup();
        db.execute(
            "INSERT INTO session_admissions VALUES(3,2,?,'started')",
            [json!(["s"]).to_string()],
        )
        .unwrap();
        db.execute("INSERT INTO state_meta VALUES('goal:s','{}')", [])
            .unwrap();
        let mut publication =
            WorkerCompressionPublication::new("child".into(), "tool".into(), vec![]);
        publication.compression_lock_holder = Some("a".into());
        let mut p = publication.payload();
        p["model_config"] = json!({"_reset_from":"wrong"});
        denied(
            mutate_worker_execution(&Store, &mut db, &op, "compression.publish", &p),
            "permission_denied",
        );
        let p = publication.payload();
        for _ in 0..2 {
            let result =
                mutate_worker_execution(&Store, &mut db, &op, "compression.publish", &p).unwrap();
            assert_eq!(result["worker_assignment"]["session_id"], "child");
        }
        assert_eq!(
            worker_retry_target(&db, &op, "compression.publish", &p).unwrap(),
            "child"
        );
        assert_eq!(worker_claim_origin(&db, "w", "child").unwrap(), "s");
        assert_eq!(
            db.query_row("SELECT lineage_json FROM session_admissions", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            json!(["s", "child"]).to_string()
        );
        assert_eq!(
            db.query_row(
                "SELECT json_extract(value,'$.status') FROM state_meta WHERE key='goal:s'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "cleared"
        );
    }
    #[test]
    fn lock_reclamation_and_orphan_reopen() {
        let (db, _) = setup();
        let claim = |holder: &str| {
            lease(
                &LocalWorkerStore,
                &db,
                "s",
                &json!({"holder":holder}),
                "compression.lock.acquire",
                false,
            )
            .unwrap()["value"]
                .clone()
        };
        assert_eq!(claim("a"), true);
        assert_eq!(claim("b"), false);
        db.execute(
            "UPDATE sessions SET ended_at=3,end_reason='compression'",
            [],
        )
        .unwrap();
        assert!(!reopen_on_connection(&Store, &db, "s").unwrap());
        db.execute("UPDATE compression_locks SET expires_at=0", [])
            .unwrap();
        assert!(reopen_on_connection(&Store, &db, "s").unwrap());
        assert_eq!(claim("b"), true);
    }
    #[test]
    fn cooldown_never_shortens_and_restore_is_exact() {
        let (db, _) = setup();
        for x in [10., 5.] {
            cooldown(
                &db,
                "s",
                "compression.cooldown.record",
                &json!({"cooldown_until":x,"error":"e"}),
            )
            .unwrap();
        }
        assert_eq!(
            db.query_row(
                "SELECT compression_failure_cooldown_until FROM sessions",
                [],
                |r| r.get::<_, f64>(0)
            )
            .unwrap(),
            10.
        );
        assert!(matches!(
            cooldown(
                &db,
                "s",
                "compression.cooldown.restore",
                &json!({"snapshot":{"session_exists":false,"cooldown_until":null,"error":null}})
            ),
            Err(WorkerError::CooldownRestoreRefused(_))
        ));
        cooldown(&db, "s", "compression.cooldown.clear", &json!({})).unwrap();
    }
}
