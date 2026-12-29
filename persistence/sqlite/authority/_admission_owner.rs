//! Authorization, execution ownership and atomic batch transitions.
use super::{_admission_store::*, _runtime};
use crate::persistence::{
    authority::admissions::*,
    core::errors::PersistenceError,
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

pub(super) fn authorize(tx: &Transaction<'_>, a: &Admit<'_, ()>) -> WorkerResult<()> {
    let s = a.session_id;
    if a.hosted.is_some() {
        return Err(fail("unsupported_admission_guard"));
    }
    if let Some(rewrite) = &a.rewrite {
        match rewrite {
            TranscriptRewrite::CarrierRewind {
                session_id,
                target_row_id,
                expected_active_ids,
                expected_target_content,
            } => {
                if session_id != s {
                    return Err(fail("stale_generation"));
                }
                let rev: i64 =
                    tx.query_row("SELECT revision FROM sessions WHERE id=?", [s], |r| {
                        r.get(0)
                    })?;
                crate::persistence::sqlite::conversation::_store::mutation_transcript::rewind_in_transaction(
                    tx,s,*target_row_id,expected_active_ids,expected_target_content,rev
                ).map_err(|e|match e{rusqlite::Error::InvalidQuery=>fail("stale_generation"),_=>e.into()})?;
            }
            TranscriptRewrite::ActiveReplace { .. } => {
                return Err(fail("unsupported_admission_guard"))
            }
        }
    }
    for id in [
        a.replaces.as_ref().map(|v| v.admission_id.as_str()),
        a.supersedes,
        a.fold.as_ref().map(|f| f.admission_id.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        if tx.execute("UPDATE session_admissions SET status='terminal',outcome='cancelled' WHERE target_session_id=? AND admission_id=? AND status='queued'",[s,id])?!=1{return Err(fail("stale_generation"))}
    }
    if let Some(prev) = &a.replaces {
        put(
            tx,
            &binding(a.principal_id, s, a.request_id),
            &json!(prev.admission_id),
        )?;
    }
    if let Some(f) = &a.fold {
        let old = require(tx, &f.admission_id)?;
        if rows(
            tx,
            "target_session_id=? AND status='queued' AND seq>?",
            params![s, old.seq],
        )?
        .iter()
        .any(|r| !f.skip_ids.contains(&r.admission_id))
        {
            return Err(fail("stale_generation"));
        }
        let payload = crate::session_rules::automation::folded_payload(Value::Object(old.payload));
        tx.execute(
            "UPDATE session_admissions SET payload_json=? WHERE admission_id=?",
            params![payload.to_string(), old.admission_id],
        )?;
    }
    if let Some(api) = &a.api_target {
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE principal_id='api' AND request_id=? AND target_session_id<>?)",[a.request_id,s],|r|r.get::<_,bool>(0))? ||
            (api.client_key && tx.query_row("SELECT EXISTS(SELECT 1 FROM state_meta WHERE key GLOB ? AND json_extract(value,'$.principal_id')='api' AND json_extract(value,'$.request_id')=? AND json_extract(value,'$.target_session_id')<>?)",params![format!("{}*",terminal::ADMISSION_PREFIX),a.request_id,s],|r|r.get::<_,bool>(0))?){return Err(fail("admission_conflict"))}
        put(
            tx,
            &format!("gateway.api.settings.v1.{s}"),
            &json!(api.settings),
        )?;
    }
    Ok(())
}
pub(super) fn current(
    db: &Connection,
    id: &str,
    epoch: i64,
    generation: i64,
) -> WorkerResult<AdmissionRecord> {
    let a = require(db, id)?;
    if a.status != AdmissionStatus::Started
        || a.owner_epoch != Some(epoch)
        || a.generation != Some(generation)
        || session_generation(db, &a.target_session_id)? != generation
    {
        return Err(fail("stale_generation"));
    }
    Ok(a)
}
fn members(db: &Connection, a: &AdmissionRecord) -> WorkerResult<Vec<AdmissionRecord>> {
    rows(db,"target_session_id=? AND owner_epoch=? AND generation=? AND status IN ('started','unknown') ORDER BY seq",params![a.target_session_id,a.owner_epoch,a.generation])
}
fn executions(db: &Connection, a: &AdmissionRecord) -> WorkerResult<Vec<String>> {
    let mut q=db.prepare("SELECT execution_id FROM worker_executions WHERE session_id IN (?,(SELECT json_extract(lineage_json,'$[#-1]') FROM session_admissions WHERE admission_id=?)) AND owner_epoch=? AND generation=?")?;
    let result = q
        .query_map(
            params![
                a.target_session_id,
                a.admission_id,
                a.owner_epoch,
                a.generation
            ],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(result)
}
pub(super) fn give_back(
    tx: &Transaction<'_>,
    epoch: i64,
    id: &str,
    generation: i64,
    prior: Option<i64>,
    batch: Option<&ReturnedBatch>,
) -> WorkerResult<AdmissionRecord> {
    let raw = require(tx, id)?;
    if raw.status == AdmissionStatus::Queued && raw.generation.is_none() {
        return Ok(raw);
    }
    let a = current(tx, id, epoch, generation)?;
    let s = &a.target_session_id;
    if generation<=0 || !executions(tx,&a)?.is_empty() || !rows(tx,"target_session_id=? AND status='terminal' AND outcome='steering' AND owner_epoch=? AND generation=?",params![s,epoch,generation])?.is_empty(){return Err(fail("stale_generation"))}
    let group = members(tx, &a)?;
    if group.iter().any(|m| m.status != AdmissionStatus::Started) {
        return Err(fail("stale_generation"));
    }
    let ids: Vec<String> = group
        .iter()
        .filter(|m| m.admission_id != id)
        .map(|m| m.admission_id.clone())
        .collect();
    check_return_batch(&ids, batch)?;
    for m in group {
        let restored = if m.admission_id == id {
            prior
        } else {
            batch
                .and_then(|b| b.get(&m.admission_id))
                .copied()
                .flatten()
        };
        tx.execute("UPDATE session_admissions SET status='queued',owner_epoch=?,generation=NULL,transcript_mark=NULL,started_at=NULL WHERE admission_id=?",params![restored,m.admission_id])?;
        drop_wait(tx, &m.admission_id)?;
    }
    tx.execute(
        "UPDATE sessions SET runtime_generation=runtime_generation-1 WHERE id=?",
        [s],
    )?;
    sync_turn_clock(tx, s)?;
    require(tx, id)
}
fn boundary(
    tx: &Transaction<'_>,
    a: &AdmissionRecord,
    notice: Option<&str>,
    replace: Option<i64>,
    metadata: Option<&Object>,
) -> WorkerResult<()> {
    let (target,mark):(String,Option<i64>)=tx.query_row("SELECT COALESCE(json_extract(lineage_json,'$[#-1]'),target_session_id),transcript_mark FROM session_admissions WHERE admission_id=?",[&a.admission_id],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let tail=tx.query_row("SELECT rowid,body FROM messages WHERE session_id=? AND json_extract(body,'$.role') NOT IN ('system','session_meta') AND COALESCE(json_extract(body,'$.active'),1) ORDER BY rowid DESC LIMIT 1",[&target],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
    if let Some((idx, raw)) = tail {
        let mut v: Value = serde_json::from_str(&raw)?;
        if notice.is_some()
            && replace.is_some_and(|i| idx > i)
            && v["role"] == "assistant"
            && v["display_kind"] == "failed_turn"
        {
            v["content"] = json!(notice);
            v["display_metadata"] = json!(metadata);
            tx.execute(
                "UPDATE messages SET body=? WHERE rowid=?",
                params![v.to_string(), idx],
            )?;
            tx.execute(
                "UPDATE sessions SET revision=revision+1 WHERE id=?",
                [&target],
            )?;
            return Ok(());
        }
        if notice.is_none()
            && (idx <= mark.unwrap_or(0)
                || !(v["role"] == "user"
                    || v["role"] == "tool"
                    || (v["role"] == "assistant"
                        && v["tool_calls"].as_array().is_some_and(|l| !l.is_empty()))))
        {
            return Ok(());
        }
    } else if notice.is_none() {
        return Ok(());
    }
    let mut body = json!({"role":"assistant","display_kind":"failed_turn","timestamp":now(),"content":notice.unwrap_or("The previous turn was interrupted before completion.")});
    if let Some(m) = metadata {
        body["display_metadata"] = json!(m);
    }
    tx.execute(
        "INSERT INTO messages(session_id,seq,body) SELECT id,row_count,? FROM sessions WHERE id=?",
        params![body.to_string(), target],
    )?;
    tx.execute(
        "UPDATE sessions SET row_count=row_count+1,revision=revision+1 WHERE id=?",
        [&target],
    )?;
    Ok(())
}
fn changed(tx: &Transaction<'_>, s: &str) -> WorkerResult<()> {
    sync_turn_clock(tx, s)?;
    tx.execute(
        "UPDATE sessions SET runtime_revision=runtime_revision+1 WHERE id=?",
        [s],
    )?;
    Ok(())
}
fn transfers(
    tx: &Transaction<'_>,
    a: &AdmissionRecord,
    items: Option<&SteerTransfers>,
    outcome: &str,
) -> WorkerResult<()> {
    if let Some(items) = items {
        _runtime::settle_steer_transfers(
            tx,
            a.owner_epoch.ok_or_else(|| fail("stale_epoch"))?,
            a.generation.ok_or_else(|| fail("stale_generation"))?,
            items,
            outcome,
        )
        .map_err(|e| match e {
            PersistenceError::AuthorityRefusal(r) => WorkerError::Refusal(r),
            _ => WorkerError::Unavailable("steering settlement failed"),
        })?;
    }
    Ok(())
}
pub(super) fn mark_unknown(
    tx: &Transaction<'_>,
    epoch: i64,
    id: &str,
    generation: i64,
    items: Option<SteerTransfers>,
) -> WorkerResult<Transition> {
    let a = require(tx, id)?;
    if a.owner_epoch != Some(epoch) || a.generation != Some(generation) {
        return Err(fail("stale_generation"));
    }
    match a.status {
        AdmissionStatus::Terminal => return Ok(Transition::Terminal),
        AdmissionStatus::Unknown => return Ok(Transition::Unknown),
        AdmissionStatus::Queued => return Err(fail("stale_generation")),
        AdmissionStatus::Started => {}
    }
    for m in members(tx, &a)? {
        tx.execute("UPDATE session_admissions SET status='unknown' WHERE admission_id=? AND status='started'",[m.admission_id])?;
    }
    transfers(tx, &a, items.as_ref(), "unknown")?;
    changed(tx, &a.target_session_id)?;
    Ok(Transition::Unknown)
}
fn finish(
    tx: &Transaction<'_>,
    a: &AdmissionRecord,
    outcome: &str,
    result: Option<&Object>,
    items: Option<&SteerTransfers>,
) -> WorkerResult<AdmissionRecord> {
    workers::clear_detached_reservation(tx, &format!("admission-worker:{}", a.admission_id))?;
    for id in executions(tx, a)? {
        if tx.query_row(
            "SELECT status='terminal' FROM worker_executions WHERE execution_id=?",
            [&id],
            |r| r.get::<_, bool>(0),
        )? {
            continue;
        }
        workers::clear_detached_reservation(tx, &id)?;
        workers::compact_terminal_receipts(tx, &id, false)?;
        tx.execute(
            "UPDATE worker_executions SET status='terminal' WHERE execution_id=?",
            [id],
        )?;
    }
    for m in members(tx, a)? {
        if a.status == AdmissionStatus::Unknown && m.status != AdmissionStatus::Unknown {
            continue;
        }
        if let Some(v) = result {
            put(
                tx,
                &format!("{}{}", terminal::RESULT_PREFIX, m.admission_id),
                &terminal::encode_result(json!(v)),
            )?;
        }
        tx.execute(
            "UPDATE session_admissions SET status='terminal',outcome=? WHERE admission_id=?",
            [outcome, &m.admission_id],
        )?;
        drop_wait(tx, &m.admission_id)?;
    }
    transfers(tx, a, items, outcome)?;
    changed(tx, &a.target_session_id)?;
    require(tx, &a.admission_id)
}
pub(super) fn settle(
    tx: &Transaction<'_>,
    epoch: i64,
    id: &str,
    generation: i64,
    d: Settle,
) -> WorkerResult<AdmissionRecord> {
    let a = current(tx, id, epoch, generation)?;
    let outcome = match d.outcome {
        Settlement::Completed => "completed",
        Settlement::Failed => "failed",
        Settlement::Rejected => "rejected",
        Settlement::Interrupted => "interrupted",
    };
    if let Some(b) = d.boundary {
        boundary(
            tx,
            &a,
            Some(&b.notice),
            b.replace_after,
            b.display_metadata.as_ref(),
        )?
    }
    finish(tx, &a, outcome, d.result.as_ref(), d.transfers.as_ref())
}
pub(super) fn resolve(
    tx: &Transaction<'_>,
    epoch: i64,
    id: &str,
    generation: i64,
    notice: Option<&str>,
    captured: Option<CapturedResult>,
    owner_settle: bool,
) -> WorkerResult<AdmissionRecord> {
    let a = require(tx, id)?;
    if a.generation != Some(generation) {
        return Err(fail("stale_generation"));
    }
    if !owner_settle
        && a.status == AdmissionStatus::Terminal
        && (a.outcome.as_deref() == Some("interrupted")
            || meta(tx, &format!("{}{id}", terminal::RESULT_PREFIX))?.is_some())
    {
        return Ok(a);
    }
    if a.status != AdmissionStatus::Unknown {
        return Err(fail("stale_generation"));
    }
    let captured = captured.filter(|_| a.owner_epoch == Some(epoch));
    let worker = format!("admission-worker:{id}");
    if workers::read_detached_holds(tx, epoch as u64)?
        .iter()
        .any(|v| {
            v["execution_id"] == worker
                || v["admission_id"] == id
                || v["session_id"] == a.target_session_id
        })
    {
        return Err(fail("unknown_execution"));
    }
    let outcome = match captured.as_ref().map(|c| &c.outcome) {
        Some(CapturedOutcome::Completed) => "completed",
        Some(CapturedOutcome::Failed) => "failed",
        _ => "interrupted",
    };
    boundary(
        tx,
        &a,
        if captured.is_some() { None } else { notice },
        None,
        None,
    )?;
    finish(tx, &a, outcome, captured.as_ref().map(|c| &c.result), None)
}
