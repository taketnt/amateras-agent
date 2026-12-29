//! Live admission ledger, request deduplication, ordered claims and wait records.
use crate::persistence::{
    authority::{
        admissions::*,
        vocabulary::{admission_fingerprint, retry_input, ADMISSION_QUEUE_MAX},
    },
    core::errors::AuthorityRefusal,
    sqlite::{
        conversation::_store::{terminal, turn_clock::sync_turn_clock},
        workers::{
            _receipt::{WorkerError, WorkerResult},
            _runtime_workers as workers,
        },
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use super::_queue_hold as holds;

use super::_admission_owner::authorize;
pub(super) fn fail(reason: &str) -> WorkerError {
    AuthorityRefusal::new(reason).into()
}
pub(super) fn valid(s: &str) -> WorkerResult<()> {
    if s.is_empty() || s.chars().count() > 1024 {
        return Err(fail("invalid_params"));
    }
    Ok(())
}
pub(super) fn session_generation(db: &Connection, sid: &str) -> WorkerResult<i64> {
    db.query_row(
        "SELECT runtime_generation FROM sessions WHERE id=?",
        [sid],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| fail("not_found"))
}
pub(super) fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AdmissionRecord> {
    let bad = |_| rusqlite::Error::InvalidQuery;
    Ok(AdmissionRecord {
        seq: r.get("seq")?,
        admission_id: r.get("admission_id")?,
        principal_id: r.get("principal_id")?,
        request_id: r.get("request_id")?,
        target_session_id: r.get("target_session_id")?,
        payload: serde_json::from_str(&r.get::<_, String>("payload_json")?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?,
        intent: r.get::<_, String>("intent")?.parse().map_err(bad)?,
        status: r.get::<_, String>("status")?.parse().map_err(bad)?,
        outcome: r.get("outcome")?,
        owner_epoch: r.get("owner_epoch")?,
        generation: r.get("generation")?,
        started_at: r.get("started_at")?,
    })
}
pub(super) fn rows(
    db: &Connection,
    filter: &str,
    p: impl rusqlite::Params,
) -> WorkerResult<Vec<AdmissionRecord>> {
    let mut stmt = db.prepare(&format!("SELECT * FROM session_admissions WHERE {filter}"))?;
    let result = stmt
        .query_map(p, row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(result)
}
pub(super) fn get(db: &Connection, id: &str) -> WorkerResult<Option<AdmissionRecord>> {
    Ok(db
        .query_row(
            "SELECT * FROM session_admissions WHERE admission_id=?",
            [id],
            row,
        )
        .optional()?)
}
pub(super) fn require(db: &Connection, id: &str) -> WorkerResult<AdmissionRecord> {
    if let Some(a) = get(db, id)? {
        return Ok(a);
    }
    retired_by_id(db, id)?.ok_or_else(|| fail("not_found"))
}
pub(super) fn meta(db: &Connection, key: &str) -> WorkerResult<Option<String>> {
    Ok(db
        .query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
            r.get(0)
        })
        .optional()?)
}
pub(super) fn put(db: &Connection, key: &str, value: &Value) -> WorkerResult<()> {
    db.execute("INSERT INTO state_meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value.to_string()])?;
    Ok(())
}
pub(super) fn digest(sid: &str, payload: &Object, intent: AdmissionIntent) -> String {
    admission_fingerprint(
        sid,
        &json!({"input":retry_input(&Value::Object(payload.clone())),"intent":intent.as_str()}),
    )
}
pub(super) fn binding(p: &str, s: &str, r: &str) -> String {
    format!(
        "gateway.queued_replacement.v1.{}",
        admission_fingerprint(s, &json!({"principal":p,"request":r}))
    )
}
pub(super) fn retired(
    db: &Connection,
    p: &str,
    s: &str,
    r: &str,
) -> WorkerResult<Option<AdmissionRecord>> {
    let Some(raw) = meta(db, &terminal::identity_key(p, s, r))? else {
        return Ok(None);
    };
    let id = serde_json::from_str::<String>(&raw).unwrap_or(raw);
    retired_by_id(db, &id)?
        .filter(|a| a.principal_id == p && a.target_session_id == s && a.request_id == r)
        .map(Some)
        .ok_or_else(|| fail("admission_conflict"))
}
pub(super) fn retired_by_id(db: &Connection, id: &str) -> WorkerResult<Option<AdmissionRecord>> {
    let Some(raw) = meta(db, &format!("{}{id}", terminal::ADMISSION_PREFIX))? else {
        return Ok(None);
    };
    let v: Value = serde_json::from_str(&raw)?;
    let a = v.get("admission").unwrap_or(&v);
    let field = |k: &str| {
        a[k].as_str()
            .map(String::from)
            .ok_or_else(|| fail("invalid_receipt"))
    };
    Ok(Some(AdmissionRecord {
        seq: a["seq"].as_i64().unwrap_or_default(),
        admission_id: field("admission_id")?,
        request_id: field("request_id")?,
        principal_id: field("principal_id")?,
        target_session_id: field("target_session_id")?,
        payload: if let Some(raw) = a["payload_json"].as_str() {
            serde_json::from_str(raw)?
        } else {
            a["payload"].as_object().cloned().unwrap_or_default()
        },
        intent: field("intent")?.parse()?,
        status: AdmissionStatus::Terminal,
        outcome: a["outcome"].as_str().map(String::from),
        generation: a["generation"].as_i64(),
        started_at: a["started_at"].as_f64(),
        owner_epoch: a["owner_epoch"].as_i64(),
    }))
}
pub(super) fn replay(
    db: &Connection,
    p: &str,
    s: &str,
    r: &str,
    d: &str,
) -> WorkerResult<Option<AdmissionRecord>> {
    if !crate::persistence::sqlite::conversation::_store::retirement::retired_in(db, s)? {
        return Ok(None);
    }
    let Some(a) = retired(db, p, s, r)? else {
        return Err(fail("not_found"));
    };
    let raw = meta(
        db,
        &format!("{}{}", terminal::ADMISSION_PREFIX, a.admission_id),
    )?
    .ok_or_else(|| fail("invalid_receipt"))?;
    let v: Value = serde_json::from_str(&raw)?;
    if v["payload_digest"] != d && v["admission"]["payload_digest"] != d {
        return Err(fail("admission_conflict"));
    }
    Ok(Some(a))
}
pub(super) fn admit(
    tx: &Transaction<'_>,
    a: &Admit<'_, ()>,
) -> WorkerResult<(AdmissionRecord, bool, AdmissionHold)> {
    let (p, s, r) = (a.principal_id, a.session_id, a.request_id);
    for v in [p, s, r] {
        valid(v)?
    }
    let d = digest(s, a.payload, a.intent);
    if let Some(old) = replay(tx, p, s, r, &d)? {
        return Ok((old, false, AdmissionHold::default()));
    }
    session_generation(tx, s)?;
    if let Some((old,hash))=tx.query_row("SELECT * FROM session_admissions WHERE principal_id=? AND target_session_id=? AND request_id=?",[p,s,r],|r|Ok((row(r)?,r.get::<_,String>("payload_digest")?))).optional()?{
        if hash!=d{return Err(fail("admission_conflict"))}
        if let Some(prev)=&a.replaces{
            if meta(tx,&binding(p,s,r))?.as_deref()!=Some(json!(prev.admission_id).to_string().as_str()){return Err(fail("admission_conflict"))}
        }
        return Ok((old,false,AdmissionHold::default()))
    }
    if tx.query_row(
        "SELECT COUNT(*) FROM session_admissions WHERE target_session_id=? AND status='queued'",
        [s],
        |r| r.get::<_, usize>(0),
    )? >= ADMISSION_QUEUE_MAX
    {
        return Err(fail("queue_full"));
    }
    raise_gate(a.gate)?;
    authorize(tx, a)?;
    for prev in [
        a.replaces.as_ref().map(|q| q.admission_id.as_str()),
        a.supersedes,
        a.fold.as_ref().map(|f| f.admission_id.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        holds::inherit_hold(tx, s, prev, r)?
    }
    if let Some(src) = a.inherits_hold_from {
        if holds::held_requests(tx, src)?.contains(r) {
            holds::add_held(tx, s, [r.to_string()])?;
        }
    }
    let kept = a.resumes_hold && holds::resume_hold(tx, s)?;
    let held = holds::held_requests(tx, s)?.contains(r);
    let id: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    tx.execute("INSERT INTO session_admissions(admission_id,request_id,principal_id,target_session_id,lineage_json,payload_json,payload_digest,intent,status,owner_epoch) VALUES(?,?,?,?,?,?,?,?,'queued',?)",params![id,r,p,s,json!([s]).to_string(),serde_json::to_string(a.payload)?,d,a.intent.as_str(),a.epoch])?;
    Ok((require(tx, &id)?, true, AdmissionHold { held, kept }))
}
pub(super) fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
pub(super) fn claim(
    tx: &Transaction<'_>,
    epoch: i64,
    s: &str,
    gate: AdmissionGate<'_>,
    head: Head<'_>,
    batch: &[String],
) -> WorkerResult<Claim> {
    check_batch(head, batch)?;
    raise_gate(gate)?;
    let generation = session_generation(tx, s)?
        .checked_add(1)
        .ok_or_else(|| fail("stale_generation"))?;
    let states = workers::worker_states(tx, s)?;
    let blocked = rows(
        tx,
        "target_session_id=? AND status IN ('started','unknown')",
        [s],
    )?;
    if states.contains("unknown") || blocked.iter().any(|r| r.status == AdmissionStatus::Unknown) {
        return Err(fail("unknown_execution"));
    }
    if !states.is_empty() || !blocked.is_empty() {
        return Ok(Claim::Empty);
    }
    let mut q = rows(
        tx,
        "target_session_id=? AND status='queued' ORDER BY (intent='redirect') DESC,seq LIMIT 1",
        [s],
    )?;
    match head {
        Head::Empty if !q.is_empty() => return Ok(Claim::Mismatch),
        Head::Exact(id) if q.first().map(|a| a.admission_id.as_str()) != Some(id) => {
            return Ok(Claim::Mismatch)
        }
        _ => {}
    }
    if q.is_empty() {
        return Ok(Claim::Empty);
    }
    if !batch.is_empty() {
        let tail = rows(
            tx,
            "target_session_id=? AND status='queued' AND seq>? ORDER BY seq LIMIT ?",
            params![s, q[0].seq, batch.len()],
        )?;
        if !tail.iter().map(|a| &a.admission_id).eq(batch.iter()) {
            return Ok(Claim::Mismatch);
        }
        q.extend(tail);
    }
    let held = holds::held_requests(tx, s)?;
    if q.iter().any(|a| held.contains(&a.request_id)) {
        return Err(fail("queue_held"));
    }
    tx.execute(
        "UPDATE sessions SET runtime_generation=? WHERE id=?",
        params![generation, s],
    )?;
    let mark: i64 = tx.query_row("SELECT COALESCE(MAX(rowid),0) FROM messages", [], |r| {
        r.get(0)
    })?;
    let started = now();
    let mut claims = Vec::new();
    for a in q {
        let id = &a.admission_id;
        if tx.execute("UPDATE session_admissions SET status='started',owner_epoch=?,generation=?,transcript_mark=?,started_at=? WHERE admission_id=? AND status='queued'",params![epoch,generation,mark,started,id])?!=1{return Err(fail("stale_generation"))}
        drop_wait(tx, id)?;
        claims.push(ClaimedAdmission {
            record: require(tx, id)?,
            transcript_mark: mark,
            queued_owner_epoch: a.owner_epoch,
            batch: vec![],
        });
    }
    sync_turn_clock(tx, s)?;
    let mut first = claims.remove(0);
    first.batch = claims;
    Ok(Claim::Claimed(Box::new(first)))
}
pub(super) fn wait_key(id: &str) -> String {
    format!("gateway.admission.wait.v1.{id}")
}
pub(super) fn drop_wait(db: &Connection, id: &str) -> WorkerResult<()> {
    db.execute("DELETE FROM state_meta WHERE key=?", [wait_key(id)])?;
    Ok(())
}
pub(super) fn held_wait(db: &Connection, id: &str) -> WorkerResult<Option<HeldWait>> {
    let Some(raw) = meta(db, &wait_key(id))? else {
        return Ok(None);
    };
    let v: Value = serde_json::from_str(&raw)?;
    Ok((|| {
        Some(HeldWait {
            epoch: v["epoch"].as_i64()?,
            generation: v["generation"].as_i64()?,
            reason: v["reason"].as_str()?.into(),
            first_observed_at: v["first_observed_at"].as_f64()?,
            deadline_at: v["deadline_at"].as_f64()?,
        })
    })())
}
