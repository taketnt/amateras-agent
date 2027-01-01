use super::{
    _executions::{check_epoch, sync_clock},
    _receipt::{drop_annotation_pages, fields, invalid, now, refuse, WorkerResult},
};
use crate::persistence::workers::executions::{DetachedStatus, UNVERIFIED_CHECK_OFFSETS_S};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const DETACHED_RECORD_PREFIX: &str = "gateway.detached_worker.v1.";
pub const DETACHED_HOLD_PREFIX: &str = "gateway.detached_worker_hold.v1.";
pub fn descendant_range(id: &str) -> (String, String) {
    (format!("{id}/child:"), format!("{id}/child;"))
}
pub fn runtime_lineage(db: &Connection, sid: &str) -> WorkerResult<Vec<String>> {
    // Admission-only stores do not install the conversation metadata columns.
    family(
        db,
        sid,
        sid,
        "p.end_reason='compression' AND coalesce(c.source,'')!='tool'
        AND json_extract(c.model_config,'$._branched_from') IS NULL
        AND json_extract(c.model_config,'$._delegate_from') IS NULL
        AND json_extract(c.model_config,'$._reset_from') IS NULL",
    )
}

/// A previous reset can separate the active transcript from its owner.
/// Use both as seeds, excluding independent forks and subagent sessions.
pub(crate) fn reset_lineage(db: &Connection, owner: &str, tip: &str) -> WorkerResult<Vec<String>> {
    use crate::persistence::sqlite::conversation::_store::sql_common::CONTINUATION_EDGE;
    family(db, owner, tip, CONTINUATION_EDGE)
}

fn family(db: &Connection, sid: &str, tip: &str, edge: &str) -> WorkerResult<Vec<String>> {
    let sql = format!(
        "WITH RECURSIVE links(parent,child) AS (
        SELECT p.id,c.id FROM sessions c JOIN sessions p ON c.parent_session_id=p.id
        WHERE {edge}
    ), family(id) AS (SELECT ?1 UNION SELECT ?2 UNION SELECT child FROM links JOIN family ON family.id=parent
        UNION SELECT parent FROM links JOIN family ON family.id=child)
    SELECT id FROM family ORDER BY id LIMIT 1025"
    );
    let mut stmt = db.prepare(&sql)?;
    let ids = stmt
        .query_map([sid, tip], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if ids.len() > 1024 {
        return Err(refuse("storage_unavailable"));
    }
    Ok(ids)
}
pub fn worker_states(db: &Connection, sid: &str) -> WorkerResult<BTreeSet<String>> {
    let targets = serde_json::to_string(&runtime_lineage(db, sid)?)?;
    let mut stmt=db.prepare("SELECT DISTINCT status FROM worker_executions WHERE session_id IN (SELECT value FROM json_each(?)) AND status IN ('registered','running','unknown')")?;
    let rows = stmt.query_map([targets], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn retired_receipt(raw: &str) -> bool {
    serde_json::from_str::<Value>(raw).is_ok_and(|v| v == json!({"retired":true}))
}
fn compact(db: &Connection, id: &str) -> WorkerResult<()> {
    drop_annotation_pages(db, id)?;
    db.execute("UPDATE worker_receipts SET result_json=? WHERE execution_id=? AND json_valid(result_json) AND (json_type(result_json,'$.messages') IS NOT NULL OR json_type(result_json,'$.session') IS NOT NULL)",params![json!({"retired":true}).to_string(),id])?;
    if id.contains("/child:") {
        db.execute("UPDATE sessions SET ended_at=?,end_reason='agent_close' WHERE ended_at IS NULL AND id=(SELECT session_id FROM worker_executions WHERE execution_id=?)",params![now(),id])?;
    }
    Ok(())
}
pub fn clear_detached_reservation(db: &Connection, id: &str) -> WorkerResult<()> {
    db.execute(
        "DELETE FROM state_meta WHERE key IN (?,?)",
        params![
            format!("{DETACHED_RECORD_PREFIX}{id}"),
            format!("{DETACHED_HOLD_PREFIX}{id}")
        ],
    )?;
    Ok(())
}
pub fn retire_child_executions(db: &Connection, id: &str) -> WorkerResult<()> {
    let (lo, hi) = descendant_range(id);
    let mut stmt=db.prepare("SELECT execution_id FROM worker_executions WHERE execution_id>=? AND execution_id<? AND status!='terminal'")?;
    let ids = stmt
        .query_map(params![lo, hi], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for child in ids {
        db.execute(
            "UPDATE worker_executions SET status='terminal' WHERE execution_id=?",
            [&child],
        )?;
        compact(db, &child)?;
    }
    Ok(())
}
pub fn compact_terminal_receipts(db: &Connection, id: &str, keep: bool) -> WorkerResult<()> {
    if !keep {
        clear_detached_reservation(db, id)?;
    }
    retire_child_executions(db, id)?;
    compact(db, id)
}
pub fn discard_orphan_workers_on_reset(db: &Connection, sessions: &[String]) -> WorkerResult<()> {
    let mut stmt=db.prepare("SELECT execution_id FROM worker_executions WHERE session_id IN (SELECT value FROM json_each(?)) AND status='unknown' AND execution_id NOT LIKE 'admission-worker:%'")?;
    let ids = stmt
        .query_map([serde_json::to_string(sessions)?], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        db.execute(
            "UPDATE worker_executions SET status='terminal' WHERE execution_id=?",
            [&id],
        )?;
        compact_terminal_receipts(db, &id, false)?;
    }
    Ok(())
}
pub(super) fn declare_detached_worker(
    db: &Connection,
    scope: &Value,
    admission: &str,
    socket: &str,
) -> WorkerResult<()> {
    if socket.is_empty() {
        return Err(invalid());
    }
    let id = scope["execution_id"].as_str().ok_or_else(invalid)?;
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|s| s.trim().to_owned());
    let v = json!({"pid":scope["pid"],"birth":scope["birth"],"execution_id":id,"generation":scope["generation"],"session_id":scope["session_id"],"admission_id":admission,"socket":socket,"boot_id":boot});
    db.execute(
        "INSERT INTO state_meta(key,value) VALUES(?,?)",
        params![format!("{DETACHED_RECORD_PREFIX}{id}"), v.to_string()],
    )?;
    Ok(())
}
fn linked(
    db: &Connection,
    key: &str,
    v: &Value,
    hold: bool,
) -> WorkerResult<Option<(u64, String)>> {
    let prefix = if hold {
        DETACHED_HOLD_PREFIX
    } else {
        DETACHED_RECORD_PREFIX
    };
    let mut required = vec![
        "pid",
        "birth",
        "execution_id",
        "generation",
        "session_id",
        "admission_id",
        "socket",
        "boot_id",
    ];
    if hold {
        required.extend([
            "target_session_id",
            "first_detected_at",
            "check_deadline_at",
        ]);
    }
    if fields(v, &required, &["stop_generation"]).is_err()
        || v["pid"].as_i64().unwrap_or_default() <= 0
        || !v["birth"].is_number()
        || !v["generation"].is_u64()
        || v.get("stop_generation").is_some_and(|n| !n.is_u64())
        || !(v["boot_id"].is_null() || v["boot_id"].is_string())
        || ["session_id", "admission_id", "socket"]
            .iter()
            .any(|&k| v[k].as_str().unwrap_or_default().is_empty())
        || hold
            && (!v["first_detected_at"].is_number()
                || !v["check_deadline_at"].is_number()
                || !v["target_session_id"].is_string())
    {
        return Ok(None);
    }
    let id = format!(
        "admission-worker:{}",
        v["admission_id"].as_str().unwrap_or_default()
    );
    if v["execution_id"] != id || key != format!("{prefix}{id}") {
        return Ok(None);
    }
    let row=db.query_row("SELECT a.owner_epoch,a.target_session_id FROM session_admissions a JOIN worker_executions w ON w.execution_id=? AND w.generation=a.generation AND w.owner_epoch=a.owner_epoch
        JOIN sessions s ON s.id=w.session_id AND s.runtime_generation=w.generation
        JOIN sessions l ON l.id=a.target_session_id AND l.runtime_generation=a.generation
        WHERE a.admission_id=? AND a.generation=? AND a.status=? AND w.kind='compute' AND w.session_id=json_extract(a.lineage_json,'$[#-1]')
        AND EXISTS (SELECT 1 FROM json_each(a.lineage_json) WHERE value=?)
        AND (w.status='terminal' OR (?6=1 AND w.status='unknown') OR (?6=0 AND w.status IN ('registered','running')))",
        params![id,v["admission_id"].as_str(),v["generation"].as_u64(),if hold{"unknown"}else{"started"},v["session_id"].as_str(),hold],|r|Ok((r.get::<_,u64>(0)?,r.get::<_,String>(1)?))).optional()?;
    Ok(row.filter(|(_, target)| !hold || v["target_session_id"].as_str() == Some(target.as_str())))
}
fn load(db: &Connection, key: &str) -> WorkerResult<Option<Value>> {
    let raw = db
        .query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()?
        .flatten();
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}
fn public(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.remove("boot_id");
    }
    v
}
fn read(db: &Connection, epoch: u64, hold: bool) -> WorkerResult<Vec<Value>> {
    check_epoch(db, epoch)?;
    let prefix = if hold {
        DETACHED_HOLD_PREFIX
    } else {
        DETACHED_RECORD_PREFIX
    };
    let mut stmt =
        db.prepare("SELECT key FROM state_meta WHERE substr(key,1,length(?1))=?1 ORDER BY key")?;
    let mut out = Vec::new();
    for k in stmt.query_map([prefix], |r| r.get::<_, String>(0))? {
        let key = k?;
        let Some(v) = load(db, &key)? else { continue };
        if linked(db, &key, &v, hold)?.is_some_and(|(owner, _)| hold || owner == epoch) {
            out.push(public(v));
        }
    }
    Ok(out)
}
pub fn read_detached_reservations(db: &Connection, epoch: u64) -> WorkerResult<Vec<Value>> {
    read(db, epoch, false)
}
pub fn read_detached_holds(db: &Connection, epoch: u64) -> WorkerResult<Vec<Value>> {
    read(db, epoch, true)
}
pub fn record_hold_stop(
    conn: &mut Connection,
    epoch: u64,
    id: &str,
    generation: u64,
) -> WorkerResult<bool> {
    let db = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_epoch(&db, epoch)?;
    let key = format!("{DETACHED_HOLD_PREFIX}{id}");
    let Some(mut v) = load(&db, &key)? else {
        return Ok(false);
    };
    if v["generation"].as_u64() != Some(generation)
        || linked(&db, &key, &v, true)?.map(|p| p.0) != Some(epoch)
    {
        return Ok(false);
    }
    v["stop_generation"] = json!(generation);
    db.execute(
        "UPDATE state_meta SET value=? WHERE key=?",
        params![v.to_string(), key],
    )?;
    db.commit()?;
    Ok(true)
}
pub(super) fn hold_unverified_loss(
    db: &Connection,
    id: &str,
    stop: Option<u64>,
) -> WorkerResult<bool> {
    let key = format!("{DETACHED_RECORD_PREFIX}{id}");
    let Some(mut v) = load(db, &key)? else {
        return Ok(false);
    };
    let Some((_, target)) = linked(db, &key, &v, false)? else {
        return Err(refuse("stale_generation"));
    };
    let at = now();
    v["target_session_id"] = json!(target);
    v["first_detected_at"] = json!(at);
    v["check_deadline_at"] = json!(at + UNVERIFIED_CHECK_OFFSETS_S.last().copied().unwrap_or(30.0));
    if stop.is_some() && stop == v["generation"].as_u64() {
        v["stop_generation"] = json!(stop);
    }
    db.execute("INSERT INTO state_meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![format!("{DETACHED_HOLD_PREFIX}{id}"),v.to_string()])?;
    db.execute("DELETE FROM state_meta WHERE key=?", [key])?;
    let (lo, hi) = descendant_range(id);
    db.execute("UPDATE worker_executions SET status='unknown' WHERE status IN ('registered','running') AND (execution_id=? OR (execution_id>=? AND execution_id<?))",params![id,lo,hi])?;
    Ok(true)
}
pub fn recheck_detached_hold(
    conn: &mut Connection,
    epoch: u64,
    id: &str,
    probe: impl FnOnce(&Value) -> DetachedStatus,
) -> WorkerResult<Value> {
    check_epoch(conn, epoch)?;
    let key = format!("{DETACHED_HOLD_PREFIX}{id}");
    let missing = json!({"status":"missing"});
    let Some(mut v) = load(conn, &key)? else {
        return Ok(missing);
    };
    if linked(conn, &key, &v, true)?.is_none() {
        return Ok(missing);
    }
    let status = probe(&v);
    let db = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_epoch(&db, epoch)?;
    if load(&db, &key)?.as_ref() != Some(&v) {
        return Ok(missing);
    }
    let Some((owner, target)) = linked(&db, &key, &v, true)? else {
        return Ok(missing);
    };
    let mut out = json!({"status":status.as_str()});
    match status {
        DetachedStatus::Alive => {
            let gen = v["generation"].as_u64().ok_or_else(invalid)?;
            if db.execute("UPDATE worker_executions SET owner_epoch=?,status=CASE WHEN status='terminal' THEN status ELSE 'running' END WHERE execution_id=? AND owner_epoch=?",params![epoch,id,owner])?!=1{return Err(refuse("stale_generation"))}
            if db.execute("UPDATE session_admissions SET status='started',owner_epoch=? WHERE target_session_id=? AND owner_epoch=? AND generation=? AND status='unknown'",params![epoch,target,owner,gen])?==0{return Err(refuse("stale_generation"))}
            let (lo, hi) = descendant_range(id);
            db.execute("UPDATE worker_executions SET owner_epoch=?,status=CASE WHEN status='unknown' THEN 'running' ELSE status END WHERE execution_id>=? AND execution_id<? AND kind='child' AND owner_epoch=?",params![epoch,lo,hi,owner])?;
            for k in [
                "target_session_id",
                "first_detected_at",
                "check_deadline_at",
            ] {
                v.as_object_mut().ok_or_else(invalid)?.remove(k);
            }
            db.execute("INSERT INTO state_meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![format!("{DETACHED_RECORD_PREFIX}{id}"),v.to_string()])?;
            db.execute(
                "UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
                [&target],
            )?;
            sync_clock(&db, &target)?;
            out["reservation"] = public(v);
        }
        DetachedStatus::Dead => {}
        _ => {
            out["check_window_expired"] =
                json!(now() >= v["check_deadline_at"].as_f64().unwrap_or_default());
            return Ok(out);
        }
    }
    db.execute("DELETE FROM state_meta WHERE key=?", [key])?;
    db.commit()?;
    Ok(out)
}

crate::native::inputs::required! {
    Head {
        target_session_id,
    }
    LiveRecord {
        check_deadline_at,
    }
    Member {
        admission_id,
        status,
    }
    Record {
        admission_id,
        birth,
        boot_id,
        execution_id,
        generation,
        pid,
        session_id,
        target_session_id,
    }
    Row {
        chat_id,
    }
    Scope {
        execution_id,
    }
}
