//! Transaction-scoped fences and immutable receipt lookups.
use crate::persistence::{
    authority::{
        admissions::{SteerEvidence, SteerTransfers, Transfer},
        vocabulary::{admission_fingerprint, retry_input, STEERING},
    },
    core::errors::{AuthorityRefusal, PersistenceError, StaleFenceKind},
    sqlite::conversation::_store::{
        retirement::retired_in,
        terminal::{identity_key, steer_evidence_key, ADMISSION_PREFIX},
    },
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const REPLACEMENT_PREFIX: &str = "gateway.queued_replacement.v1.";
pub const WAIT_PREFIX: &str = "gateway.admission.wait.v1.";
pub type RuntimeResult<T> = Result<T, PersistenceError>;

pub fn refuse(reason: &str) -> PersistenceError {
    let entity = "authority".to_owned();
    let entity_id = String::new();
    let kind = match reason {
        "stale_epoch" => StaleFenceKind::StaleEpoch,
        "stale_generation" => StaleFenceKind::StaleGeneration,
        "revision_conflict" => StaleFenceKind::RevisionConflict,
        "unknown_execution" => return PersistenceError::UnknownExecution { entity, entity_id },
        "permission_denied" => return PersistenceError::ProofRejected { entity, entity_id },
        _ => return AuthorityRefusal::new(reason).into(),
    };
    PersistenceError::FenceStale {
        kind,
        entity,
        entity_id,
    }
}

pub fn sql_error(e: rusqlite::Error) -> PersistenceError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            PersistenceError::contention("runtime store busy")
        }
        _ => PersistenceError::StoreUnavailable("runtime database operation failed".into()),
    }
}

pub fn decode(raw: &str) -> RuntimeResult<Value> {
    serde_json::from_str(raw)
        .map_err(|_| PersistenceError::CorruptStoreError("invalid runtime JSON".into()))
}

pub fn write<T>(
    db: &mut Connection,
    f: impl FnOnce(&Transaction<'_>) -> RuntimeResult<T>,
) -> RuntimeResult<T> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_error)?;
    let result = f(&tx)?;
    tx.commit().map_err(sql_error)?;
    Ok(result)
}

pub fn text(s: &str) -> RuntimeResult<&str> {
    if s.is_empty() || s.chars().count() > 1024 {
        Err(refuse("invalid_params"))
    } else {
        Ok(s)
    }
}
pub fn epoch(db: &Connection, expected: impl TryInto<i64>) -> RuntimeResult<()> {
    let expected = expected.try_into().map_err(|_| refuse("stale_epoch"))?;
    if expected <= 0
        || !db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM runtime_epoch WHERE singleton=1 AND epoch=?1)",
                [expected],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql_error)?
    {
        return Err(refuse("stale_epoch"));
    }
    Ok(())
}

pub fn session(db: &Connection, sid: &str) -> RuntimeResult<(i64, i64)> {
    db.query_row(
        "SELECT runtime_revision,runtime_generation FROM sessions WHERE id=?1",
        [text(sid)?],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(sql_error)?
    .ok_or_else(|| refuse("not_found"))
}

pub fn meta(db: &Connection, key: &str) -> RuntimeResult<Option<String>> {
    db.query_row("SELECT value FROM state_meta WHERE key=?1", [key], |r| {
        r.get(0)
    })
    .optional()
    .map_err(sql_error)
}

pub fn put(db: &Connection, key: &str, value: &str) -> RuntimeResult<()> {
    db.execute("INSERT INTO state_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value]).map_err(sql_error)?;
    Ok(())
}

pub fn replay_mutation_receipt(
    db: &Connection,
    key: &str,
    digest: &str,
) -> RuntimeResult<Option<Value>> {
    let Some(raw) = meta(db, key)? else {
        return Ok(None);
    };
    let receipt = decode(&raw)?;
    if receipt["digest"] != digest {
        return Err(refuse("admission_conflict"));
    }
    if !receipt["result"].is_object() {
        return Err(refuse("storage_unavailable"));
    }
    Ok(Some(receipt["result"].clone()))
}

pub fn replacement_binding(principal: &str, sid: &str, request: &str) -> String {
    format!(
        "{REPLACEMENT_PREFIX}{}",
        admission_fingerprint(sid, &json!({"principal":principal,"request":request}))
    )
}
pub fn retire_replaced_input(
    tx: &Transaction<'_>,
    admission: &str,
    binding: &str,
) -> RuntimeResult<()> {
    if !binding.starts_with(REPLACEMENT_PREFIX) {
        return Err(refuse("invalid_params"));
    }
    if tx.execute("UPDATE session_admissions SET status='terminal',outcome='cancelled' WHERE admission_id=?1 AND status='queued'",[text(admission)?]).map_err(sql_error)?!=1{
        return Err(refuse("admission_started"));
    }
    put(tx, binding, &json!(admission).to_string())
}

pub fn check_replaced_input(db: &Connection, admission: &str, binding: &str) -> RuntimeResult<()> {
    if meta(db, binding)?
        .as_deref()
        .map(decode)
        .transpose()?
        .as_ref()
        .and_then(Value::as_str)
        != Some(admission)
    {
        return Err(refuse("admission_conflict"));
    }
    Ok(())
}

pub fn settle_steer_transfers(
    tx: &Transaction<'_>,
    owner: i64,
    generation: i64,
    transfers: &SteerTransfers,
    outcome: &str,
) -> RuntimeResult<()> {
    epoch(tx, owner)?;
    for (admission, delivered) in transfers {
        if matches!(delivered, Transfer::Confirmed(false)) {
            tx.execute("UPDATE session_admissions SET status='queued',outcome=NULL,generation=NULL
                WHERE admission_id=?1 AND status='terminal' AND outcome=?2 AND owner_epoch=?3 AND generation=?4",
                params![admission,STEERING,owner,generation]).map_err(sql_error)?;
            continue;
        }
        let status = if outcome == "completed" {
            "steered"
        } else {
            "interrupted"
        };
        let n=tx.execute("UPDATE session_admissions SET outcome=?1 WHERE admission_id=?2 AND status='terminal'
            AND outcome=?3 AND owner_epoch=?4 AND generation=?5",params![status,admission,STEERING,owner,generation]).map_err(sql_error)?;
        if n == 1 && status == "interrupted" {
            let evidence = match delivered {
                Transfer::Evidence(SteerEvidence::Consumed) => "consumed",
                Transfer::Evidence(SteerEvidence::NeedsConfirmation) => "needs_confirmation",
                _ => "unknown",
            };
            put(
                tx,
                &steer_evidence_key(admission),
                &json!(evidence).to_string(),
            )?;
        }
    }
    Ok(())
}

pub fn terminal_admission(db: &Connection, admission: &str) -> RuntimeResult<Option<Value>> {
    meta(db, &format!("{ADMISSION_PREFIX}{admission}"))?
        .as_deref()
        .map(decode)
        .transpose()
}
pub fn terminal_api_admissions(db: &Connection, request: &str) -> RuntimeResult<Vec<Value>> {
    let mut q=db.prepare("SELECT value FROM state_meta WHERE key GLOB ?1 AND json_extract(value,'$.principal_id')='api' AND json_extract(value,'$.request_id')=?2").map_err(sql_error)?;
    let rows = q
        .query_map(params![format!("{ADMISSION_PREFIX}*"), request], |r| {
            r.get::<_, String>(0)
        })
        .map_err(sql_error)?;
    rows.map(|v| decode(&v.map_err(sql_error)?)).collect()
}

pub fn retry_terminal_admission(
    db: &Connection,
    owner: i64,
    principal: &str,
    sid: &str,
    request: &str,
    payload: &Value,
    intent: &str,
) -> RuntimeResult<Option<Value>> {
    for s in [principal, sid, request] {
        text(s)?;
    }
    epoch(db, owner)?;
    if !retired_in(db, sid).map_err(sql_error)? {
        return Ok(None);
    }
    let raw =
        meta(db, &identity_key(principal, sid, request))?.ok_or_else(|| refuse("not_found"))?;
    let key = decode(&raw)?;
    let mut v = terminal_admission(
        db,
        key.as_str().ok_or_else(|| refuse("storage_unavailable"))?,
    )?
    .ok_or_else(|| refuse("not_found"))?;
    let digest = admission_fingerprint(sid, &json!({"input":retry_input(payload),"intent":intent}));
    if v["payload_digest"] != digest {
        return Err(refuse("admission_conflict"));
    }
    let m = v
        .as_object_mut()
        .ok_or_else(|| refuse("storage_unavailable"))?;
    for k in ["payload_digest", "lineage_json", "retired_at"] {
        m.remove(k);
    }
    if let Some(raw) = m.remove("payload_json") {
        m.insert(
            "payload".into(),
            decode(raw.as_str().ok_or_else(|| refuse("storage_unavailable"))?)?,
        );
    }
    m.entry("started_at").or_insert(Value::Null);
    Ok(Some(v))
}

pub fn worker_assignment(
    db: &Connection,
    execution: &str,
    sid: &str,
    generation: i64,
) -> RuntimeResult<Value> {
    let row=db.query_row("SELECT session_id,generation,owner_epoch,status,kind,last_sequence FROM worker_executions WHERE execution_id=?1",[execution],
        |r|Ok(json!({"execution_id":execution,"session_id":r.get::<_,String>(0)?,"generation":r.get::<_,i64>(1)?,
            "owner_epoch":r.get::<_,i64>(2)?,"status":r.get::<_,String>(3)?,"kind":r.get::<_,String>(4)?,"last_sequence":r.get::<_,i64>(5)?})))
        .optional().map_err(sql_error)?.ok_or_else(||refuse("not_found"))?;
    if row["session_id"] != sid {
        return Err(refuse("permission_denied"));
    }
    if generation < 0 || row["generation"] != generation || session(db, sid)?.1 != generation {
        return Err(refuse("stale_generation"));
    }
    Ok(row)
}
pub fn secret_digest(secret: &str) -> RuntimeResult<String> {
    Ok(format!("{:x}", Sha256::digest(text(secret)?.as_bytes())))
}
