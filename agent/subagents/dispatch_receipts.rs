//! Durable dispatch admission per profile connection and conversation lineage.
//! Commit before dispatch. A crash or ambiguous return never causes a resend.
use super::owner_identity::ExecutionOwner;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(crate) fn canonical(value: &Value) -> String {
    let mut out = String::new();
    for unit in value.to_string().encode_utf16() {
        if unit >= 127 {
            out.push_str(&format!("\\u{unit:04x}"))
        } else {
            out.push(unit as u8 as char)
        }
    }
    out
}
pub fn payload_digest(payload: &Value) -> String {
    format!("{:x}", Sha256::digest(canonical(&json!([payload]))))[..32].into()
}
pub(crate) fn sql(e: rusqlite::Error) -> String {
    e.to_string()
}
pub fn ensure_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS subagent_generations(
        parent TEXT PRIMARY KEY,generation INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS subagent_dispatch_receipts(
        parent TEXT NOT NULL,request TEXT NOT NULL,generation INTEGER NOT NULL,payload TEXT NOT NULL,
        state TEXT NOT NULL,delegation TEXT,partial INTEGER NOT NULL DEFAULT 0,submitted INTEGER NOT NULL DEFAULT 0,
        receipt TEXT,PRIMARY KEY(parent,request));").map_err(sql)
}
/// Call only when the execution authority has granted the named generation.
pub fn bind_generation(db: &Connection, owner: &ExecutionOwner) -> Result<(), String> {
    owner.verify(owner)?;
    ensure_schema(db)?;
    let n = db
        .execute(
            "INSERT INTO subagent_generations VALUES(?1,?2) ON CONFLICT(parent)
        DO UPDATE SET generation=excluded.generation WHERE generation<=excluded.generation",
            params![owner.parent, owner.generation],
        )
        .map_err(sql)?;
    if n != 1 {
        return Err("Stale execution generation".into());
    }
    Ok(())
}
pub(crate) fn verify(db: &Connection, owner: &ExecutionOwner) -> Result<(), String> {
    owner.verify(owner)?;
    let current: i64 = db
        .query_row(
            "SELECT generation FROM subagent_generations WHERE parent=?",
            [&owner.parent],
            |r| r.get(0),
        )
        .map_err(sql)?;
    if current != owner.generation {
        return Err("Stale execution generation".into());
    }
    Ok(())
}
pub struct Admission<'a> {
    db: &'a Connection,
    owner: &'a ExecutionOwner,
    request: &'a str,
}
impl Admission<'_> {
    fn update(&self, clause: &str, value: Value) -> Result<(), String> {
        let query=format!("UPDATE subagent_dispatch_receipts SET {clause} WHERE parent=?1 AND request=?2 AND generation=?3
            AND state='admitting' AND generation=(SELECT generation FROM subagent_generations WHERE parent=?1)");
        let n = self
            .db
            .execute(
                &query,
                params![
                    self.owner.parent,
                    self.request,
                    self.owner.generation,
                    value.to_string()
                ],
            )
            .map_err(sql)?;
        if n != 1 {
            return Err("Admission no longer owned".into());
        }
        Ok(())
    }
    pub fn note_delegation(&self, id: &str) -> Result<(), String> {
        if id.trim().is_empty() {
            return Err("Missing delegation".into());
        }
        self.update("delegation=json_extract(?4,'$')", json!(id))
    }
    pub fn note_split_batch(&self) -> Result<(), String> {
        self.update("partial=1,submitted=?4", json!(0))
    }
    pub fn note_submitted(&self, partial: bool) -> Result<(), String> {
        self.update("submitted=1,partial=?4", json!(partial as i64))
    }
    fn settle(&self, reply: &Value) -> Result<(), String> {
        self.update("state='admitted',receipt=?4", reply.clone())
    }
}
fn replay(mut reply: Value) -> Value {
    if reply.is_object() {
        reply["replayed"] = json!(true);
        reply["replay_note"] = json!("Original dispatch receipt. No new subagent was started.");
    }
    reply
}
pub fn admit(
    db: &mut Connection,
    owner: &ExecutionOwner,
    request: &str,
    payload: &Value,
    run: impl FnOnce(&Admission<'_>) -> Result<Value, String>,
) -> Result<Value, String> {
    if !db.is_autocommit() || request.trim().is_empty() || !payload.is_object() {
        return Err("Invalid durable admission".into());
    }
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sql)?;
    verify(&tx, owner)?;
    let digest = payload_digest(payload);
    let inserted = tx
        .execute(
            "INSERT INTO subagent_dispatch_receipts(parent,request,generation,payload,state)
        VALUES(?1,?2,?3,?4,'admitting') ON CONFLICT(parent,request) DO NOTHING",
            params![owner.parent, request, owner.generation, digest],
        )
        .map_err(sql)?;
    if inserted == 0 {
        let (hash,state,raw,generation):(String,String,Option<String>,i64)=tx.query_row(
            "SELECT payload,state,receipt,generation FROM subagent_dispatch_receipts WHERE parent=? AND request=?",
            params![owner.parent,request],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(sql)?;
        if generation != owner.generation {
            return Err("Request belongs to a different execution generation".into());
        }
        if hash != digest {
            return Err("Request ID already used with different arguments".into());
        }
        if state != "admitted" {
            return Err(
                "Dispatch outcome unknown. Inspect the delegation ledger before continuing.".into(),
            );
        }
        return serde_json::from_str(&raw.ok_or("Missing dispatch receipt")?)
            .map(replay)
            .map_err(|_| "Malformed dispatch receipt".into());
    }
    tx.commit().map_err(sql)?;
    let held = Admission { db, owner, request };
    verify(db, owner)?;
    let result = run(&held)?;
    held.settle(&result)?;
    Ok(result)
}
/// Recovery may fill a receipt only with matching proof from the local ledger.
pub fn recover_receipt(
    db: &mut Connection,
    owner: &ExecutionOwner,
    request: &str,
    row: &Value,
) -> Result<Value, String> {
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sql)?;
    verify(&tx, owner)?;
    let existing:Option<(String,i64,i64)>=tx.query_row("SELECT delegation,submitted,generation FROM subagent_dispatch_receipts
        WHERE parent=? AND request=? AND partial=0 AND state='admitting' AND delegation IS NOT NULL",
        params![owner.parent,request],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(sql)?;
    let (id, submitted, generation) = existing.ok_or("No recoverable receipt")?;
    if generation != owner.generation
        || row["delegation_id"] != id.as_str()
        || row["parent_session_id"] != owner.parent.as_str()
        || row["generation"].as_i64() != Some(generation)
        || (submitted != 1
            && !matches!(
                row["state"].as_str(),
                Some(
                    "completed"
                        | "error"
                        | "failed"
                        | "failure"
                        | "timeout"
                        | "interrupted"
                        | "stalled"
                )
            ))
    {
        return Err("Insufficient proof of dispatch".into());
    }
    let reply = json!({"status":"dispatched","delegation_id":id,"ledger_state":row["state"],"recovered_from":"delegation_ledger"});
    tx.execute("UPDATE subagent_dispatch_receipts SET state='admitted',receipt=? WHERE parent=? AND request=?",
        params![reply.to_string(),owner.parent,request]).map_err(sql)?;
    tx.commit().map_err(sql)?;
    Ok(replay(reply))
}
pub fn held_request_ids(
    db: &Connection,
    owner: &ExecutionOwner,
) -> Result<BTreeSet<String>, String> {
    verify(db, owner)?;
    let mut stmt = db
        .prepare(
            "SELECT request FROM subagent_dispatch_receipts WHERE parent=? AND state='admitting'",
        )
        .map_err(sql)?;
    let rows = stmt
        .query_map([&owner.parent], |r| r.get::<_, String>(0))
        .map_err(sql)?;
    rows.collect::<Result<_, _>>().map_err(sql)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        delegation_id,
        reason,
        status,
    }
    Record {
        children_may_start,
        delegation_id,
        owner,
        partial_submission,
        payload,
        pid,
        pid_started,
        receipt || "",
        state,
        submitted,
    }
    Row {
        state,
    }
}

pub const CONCURRENT_WAIT_S: f64 = 10.0;
pub const RETENTION_S: usize = 7 * 24 * 3600;

crate::native::inputs::required! {
    Data {
        delegation_id,
    }
    Record {
        delegation_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        delegation_id ["delegation_id"],
        error ["error"],
        results ["results"],
        status ["status"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Record {
        submitted_or_partial_submission ["submitted", "partial_submission"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        name,
    }
    Tc {
        function,
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_replay_note ["replay_note"],
        set_replayed ["replayed"] => true,
    }
    Record {
        set_delegation_id ["delegation_id"],
        set_partial_submission ["partial_submission"],
        set_submitted ["submitted"] => true,
    }
    Updated {
        set_delegation_id ["delegation_id"],
    }
}

crate::native::inputs::checks! {
    Data {
        reason_is_admission_failed ["reason"] eq => "admission_failed",
        status_is_rejected ["status"] eq => "rejected",
    }
    Record {
        has_children_may_start ["children_may_start"] truthy,
        has_partial_submission ["partial_submission"] truthy,
        has_submitted ["submitted"] truthy,
    }
}
