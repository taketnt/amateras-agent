//! Registration and adoption share the authority epoch, worker generation and admission fences.
use super::{
    _receipt::{invalid, refuse, WorkerResult},
    _runtime_workers::{runtime_lineage, worker_states},
};
use crate::persistence::{
    core::{
        fences::{AuthorityEpoch, ExecutionGeneration},
        identity::SessionId,
    },
    workers::executions::{
        RegisterOptions, WorkerExecutionId, WorkerExecutionRecord, WorkerKind, WorkerStatus,
    },
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
pub(super) fn check_epoch(db: &Connection, epoch: u64) -> WorkerResult<()> {
    let actual: Option<u64> = db
        .query_row(
            "SELECT epoch FROM runtime_epoch WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if actual != Some(epoch) {
        return Err(refuse("stale_epoch"));
    }
    Ok(())
}
pub(super) fn secret_digest(secret: &str) -> WorkerResult<String> {
    if secret.is_empty() || secret.chars().count() > 1024 {
        return Err(invalid());
    }
    Ok(format!("{:x}", Sha256::digest(secret.as_bytes())))
}
pub(super) fn record(db: &Connection, id: &str) -> WorkerResult<Option<WorkerExecutionRecord>> {
    let row=db.query_row("SELECT session_id,kind,owner_epoch,generation,status,last_sequence FROM worker_executions WHERE execution_id=?",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,u64>(2)?,r.get::<_,u64>(3)?,r.get::<_,String>(4)?,r.get::<_,i64>(5)?))).optional()?;
    let Some((sid, k, epoch, generation, s, last_sequence)) = row else {
        return Ok(None);
    };
    let kind = match k.as_str() {
        "cron" => WorkerKind::Cron,
        "compute" => WorkerKind::Compute,
        "child" => WorkerKind::Child,
        "kanban" => WorkerKind::Kanban,
        _ => return Err(invalid()),
    };
    let status = match s.as_str() {
        "registered" => WorkerStatus::Registered,
        "running" => WorkerStatus::Running,
        "unknown" => WorkerStatus::Unknown,
        "terminal" => WorkerStatus::Terminal,
        _ => return Err(invalid()),
    };
    Ok(Some(WorkerExecutionRecord {
        execution_id: WorkerExecutionId(id.into()),
        session_id: SessionId(sid),
        kind,
        owner_epoch: AuthorityEpoch::new(epoch),
        generation: ExecutionGeneration::new(generation),
        status,
        last_sequence,
    }))
}
pub(super) fn check_secret(db: &Connection, id: &str, secret: &str) -> WorkerResult<bool> {
    let stored: String = db.query_row(
        "SELECT adoption_digest FROM worker_executions WHERE execution_id=?",
        [id],
        |r| r.get(0),
    )?;
    let digest = secret_digest(secret)?;
    Ok(stored.len() == digest.len()
        && stored
            .bytes()
            .zip(digest.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0)
}
pub(super) fn generation(db: &Connection, sid: &str) -> WorkerResult<u64> {
    db.query_row(
        "SELECT runtime_generation FROM sessions WHERE id=?",
        [sid],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| refuse("not_found"))
}
pub fn register_worker_execution(
    conn: &mut Connection,
    o: &RegisterOptions,
) -> WorkerResult<WorkerExecutionRecord> {
    let id = &o.execution_id.0;
    let sid = &o.session_id.0;
    if [id, sid]
        .iter()
        .any(|s| s.is_empty() || s.chars().count() > 1024)
    {
        return Err(invalid());
    }
    let digest = secret_digest(&o.adoption_secret)?;
    let db = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_epoch(&db, o.epoch.value())?;
    if generation(&db, sid)? != o.generation.value() {
        return Err(refuse("stale_generation"));
    }
    if let Some(old) = record(&db, id)? {
        if old.session_id != o.session_id
            || old.kind != o.kind
            || old.owner_epoch != o.epoch
            || old.generation != o.generation
            || !check_secret(&db, id, &o.adoption_secret)?
        {
            return Err(refuse("admission_conflict"));
        }
        return Ok(old);
    }
    let targets = serde_json::to_string(&runtime_lineage(&db, sid)?)?;
    if o.require_idle&&db.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id IN (SELECT value FROM json_each(?)) AND status IN ('queued','started','unknown'))",[&targets],|r|r.get::<_,bool>(0))?{return Err(refuse("stale_generation"))}
    if !worker_states(&db, sid)?.is_empty() {
        return Err(refuse("stale_generation"));
    }
    if db.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id IN (SELECT value FROM json_each(?)) AND status='unknown')",[&targets],|r|r.get::<_,bool>(0))?{return Err(refuse("unknown_execution"))}
    db.execute("INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest) VALUES(?,?,?,?,?,'registered',?)",params![id,sid,o.kind.as_str(),o.epoch.value(),o.generation.value(),digest])?;
    let out = record(&db, id)?.ok_or_else(invalid)?;
    db.commit()?;
    Ok(out)
}
pub(super) fn sync_clock(db: &Connection, sid: &str) -> WorkerResult<()> {
    db.execute("UPDATE sessions SET turn_started_at=(SELECT min(started_at) FROM session_admissions WHERE target_session_id=?1 AND status='started') WHERE id=?1 AND ended_at IS NULL",[sid])?;
    Ok(())
}
pub fn adopt_worker_execution(
    conn: &mut Connection,
    epoch: u64,
    id: &str,
    sid: &str,
    gen: u64,
    secret: &str,
) -> WorkerResult<WorkerExecutionRecord> {
    let db = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_epoch(&db, epoch)?;
    let old = record(&db, id)?.ok_or_else(|| refuse("not_found"))?;
    if old.session_id.0 != sid {
        return Err(refuse("permission_denied"));
    }
    if old.status == WorkerStatus::Terminal
        || old.generation.value() != gen
        || generation(&db, sid)? != gen
    {
        return Err(refuse("stale_generation"));
    }
    if !check_secret(&db, id, secret)? {
        return Err(refuse("permission_denied"));
    }
    let owner = old.owner_epoch.value();
    if id.starts_with("admission-worker:") && owner != epoch {
        return Err(refuse("stale_epoch"));
    }
    let members = {
        let mut stmt=db.prepare("SELECT admission_id,target_session_id FROM session_admissions WHERE generation=?1 AND owner_epoch=?2 AND status IN ('started','unknown') AND (target_session_id=?3 OR EXISTS(SELECT 1 FROM json_each(lineage_json) WHERE value=?3)) ORDER BY seq")?;
        let rows = stmt.query_map(params![gen, owner, sid], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if let Some((_, target)) = members.first() {
        for (admission, linked) in &members {
            if linked != target {
                return Err(refuse("admission_conflict"));
            }
            if db.execute("UPDATE session_admissions SET owner_epoch=?,status='started' WHERE admission_id=? AND generation=? AND owner_epoch=? AND status IN ('started','unknown')",params![epoch,admission,gen,owner])?!=1{return Err(refuse("stale_generation"))}
        }
        sync_clock(&db, target)?;
    }
    if db.execute(
        "UPDATE worker_executions SET owner_epoch=?,status='running' WHERE execution_id=?",
        params![epoch, id],
    )? != 1
    {
        return Err(refuse("stale_generation"));
    }
    let out = record(&db, id)?.ok_or_else(invalid)?;
    db.commit()?;
    Ok(out)
}

crate::native::inputs::required! {
    Linked {
        admission_id,
        target_session_id,
    }
    Old {
        adoption_digest,
        generation,
        kind,
        owner_epoch,
        session_id,
    }
    Row {
        adoption_digest,
        owner_epoch,
        status,
    }
    Session {
        runtime_generation,
    }
}
