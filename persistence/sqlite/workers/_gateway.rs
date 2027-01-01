use super::{
    _executions::{check_epoch, check_secret, generation, record, secret_digest, sync_clock},
    _receipt::{apply_worker_receipt, fields, invalid, now, refuse, WorkerResult},
    _runtime_workers::{
        compact_terminal_receipts, declare_detached_worker, descendant_range, hold_unverified_loss,
        worker_states,
    },
};
use crate::{
    persistence::{
        authority::{
            coordination::DELEGATION_MAX_DELIVERY_ATTEMPTS, vocabulary::admission_fingerprint,
        },
        core::{fences::ExecutionGeneration, identity::SessionId},
        workers::{
            delegations::DelegationInput,
            executions::{
                AdmissionWorkerScope, ReserveChildOptions, ReserveForAdmissionOptions,
                WorkerExecutionId, WorkerExecutionRecord, WorkerOperation,
            },
        },
    },
    session_rules::{
        legacy_local::{same_owner, OwnerRule},
        session_ids::new_session_id,
    },
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

pub fn verify_claim(
    db: &Connection,
    id: &str,
    sid: &str,
    gen: u64,
    claim: &str,
) -> WorkerResult<WorkerExecutionRecord> {
    let row = record(db, id)?.ok_or_else(|| refuse("not_found"))?;
    if row.session_id.0 != sid {
        return Err(refuse("permission_denied"));
    }
    if row.generation.value() != gen {
        return Err(refuse("stale_generation"));
    }
    if !check_secret(db, id, claim)? {
        return Err(refuse("permission_denied"));
    }
    Ok(row)
}
pub fn execution_session(db: &Connection, id: &str) -> WorkerResult<Option<String>> {
    if id.is_empty() {
        return Ok(None);
    }
    Ok(db
        .query_row(
            "SELECT session_id FROM worker_executions WHERE execution_id=?",
            [id],
            |r| r.get(0),
        )
        .optional()?)
}
pub fn has_live_worker(db: &Connection) -> WorkerResult<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_executions WHERE status!='terminal')",
        [],
        |r| r.get(0),
    )?)
}

pub fn reserve_admission_worker(
    conn: &mut Connection,
    o: &ReserveForAdmissionOptions,
) -> WorkerResult<AdmissionWorkerScope> {
    if o.pid <= 0
        || !o.birth.is_finite()
        || o.secret.is_empty()
        || o.principal_id.is_empty()
        || o.profile_id.is_empty()
    {
        return Err(invalid());
    }
    let db = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let epoch = o.epoch.value();
    check_epoch(&db, epoch)?;
    let admission = &o.admission_id.0;
    let (principal,owner,gen,sid)=db.query_row("SELECT principal_id,target_session_id,generation,json_extract(lineage_json,'$[#-1]') FROM session_admissions WHERE admission_id=? AND status='started' AND owner_epoch=?",params![admission,epoch],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,u64>(2)?,r.get::<_,Option<String>>(3)?))).optional()?.ok_or_else(||refuse("producer_not_started"))?;
    let rule = o.owner.as_ref().map(|r| OwnerRule {
        host_subject: r.host_subject.clone(),
        login_providers: r.login_providers.clone(),
        messaging_labels: r.messaging_labels.clone(),
    });
    if !same_owner(&principal, &o.principal_id, rule.as_ref()) {
        return Err(refuse("permission_denied"));
    }
    let sid = sid.unwrap_or_else(|| owner.clone());
    if generation(&db, &owner)? != gen || generation(&db, &sid)? != gen {
        return Err(refuse("stale_generation"));
    }
    let id = format!("admission-worker:{admission}");
    if record(&db, &id)?.is_some() {
        return Err(refuse("admission_conflict"));
    }
    if !worker_states(&db, &sid)?.is_empty() {
        return Err(refuse("stale_generation"));
    }
    let mut scope = json!({"profile_id":o.profile_id,"session_id":sid,"execution_id":id,"generation":gen,"pid":o.pid,"birth":o.birth,"secret":o.secret});
    scope["principal"] = json!(o.worker_subject.as_deref().unwrap_or(&o.principal_id));
    let digest = secret_digest(&admission_fingerprint(&sid, &scope))?;
    db.execute("INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest) VALUES(?,?,'compute',?,?,'registered',?)",params![id,sid,epoch,gen,digest])?;
    if let Some(socket) = &o.detach_socket {
        declare_detached_worker(&db, &scope, admission, socket)?;
    }
    db.commit()?;
    Ok(AdmissionWorkerScope {
        profile_id: o.profile_id.clone(),
        session_id: SessionId(sid),
        execution_id: WorkerExecutionId(id),
        generation: ExecutionGeneration::new(gen),
        pid: o.pid,
        birth: o.birth,
        secret: o.secret.clone(),
        epoch: o.epoch,
    })
}
pub fn lose_admission_worker(
    conn: &mut Connection,
    admission: &str,
    scope: &AdmissionWorkerScope,
    stop: Option<u64>,
) -> WorkerResult<()> {
    let db = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let epoch = scope.epoch.value();
    check_epoch(&db, epoch)?;
    let id = &scope.execution_id.0;
    let gen = scope.generation.value();
    if id != &format!("admission-worker:{admission}") {
        return Err(refuse("permission_denied"));
    }
    let target:String=db.query_row("SELECT a.target_session_id FROM session_admissions a JOIN worker_executions w ON w.owner_epoch=a.owner_epoch AND w.generation=a.generation WHERE a.admission_id=? AND a.owner_epoch=? AND a.generation=? AND a.status='started' AND w.execution_id=?",params![admission,epoch,gen,id],|r|r.get(0)).optional()?.ok_or_else(||refuse("stale_generation"))?;
    if !hold_unverified_loss(&db, id, stop)? {
        db.execute(
            "UPDATE worker_executions SET status='terminal' WHERE execution_id=?",
            [id],
        )?;
        compact_terminal_receipts(&db, id, false)?;
    }
    db.execute("UPDATE session_admissions SET status='unknown' WHERE target_session_id=? AND generation=? AND owner_epoch=? AND status='started'",params![target,gen,epoch])?;
    sync_clock(&db, &target)?;
    db.commit()?;
    Ok(())
}
pub fn reserve_child(
    conn: &mut Connection,
    op: &WorkerOperation,
    o: &ReserveChildOptions,
) -> WorkerResult<Value> {
    let secret = match &o.secret {
        DelegationInput::Typed(s) => s,
        DelegationInput::Raw(_) => return Err(invalid()),
    };
    if !(16..=256).contains(&secret.chars().count())
        || o.pid <= 0
        || !o.birth.is_finite()
        || o.principal.is_empty()
    {
        return Err(invalid());
    }
    apply_worker_receipt(
        conn,
        op,
        "child.reserve",
        &json!({"secret":secret}),
        |db, sid, _| {
            let (lo, hi) = descendant_range(&op.execution_id.0);
            let live:i64=db.query_row("SELECT count(*) FROM worker_executions WHERE execution_id>=? AND execution_id<? AND instr(substr(execution_id,?),'/')=0 AND status!='terminal'",params![lo,hi,lo.chars().count()+1],|r|r.get(0))?;
            if let Some(reason) = &o.refused {
                return Ok(json!({"refused":reason}));
            }
            if lo.matches("/child:").count() as i64 > o.max_spawn_depth {
                return Ok(json!({"refused":"delegation_depth_exceeded"}));
            }
            if live >= o.max_concurrent_children {
                return Ok(json!({"refused":"delegation_capacity"}));
            }
            let child = new_session_id(None, 8)?;
            let id: String =
                db.query_row("SELECT ? || lower(hex(randomblob(8)))", [lo], |r| r.get(0))?;
            let todos = json!({"todos":[],"revision":0});
            db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,model_config,parent_session_id,profile_name,started_at) SELECT ?,0,'new',0,?,'subagent',?,id,profile_name,? FROM sessions WHERE id=?",params![child,todos.to_string(),json!({"_delegate_from":sid}).to_string(),now(),sid])?;
            let scope = json!({"session_id":child,"execution_id":id,"generation":0,"secret":secret,"pid":o.pid,"birth":o.birth,"principal":o.principal,"profile_id":o.profile_id});
            let digest = secret_digest(&admission_fingerprint(&child, &scope))?;
            db.execute("INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest) VALUES(?,?,'child',?,0,'running',?)",params![id,child,op.epoch.value(),digest])?;
            Ok(json!({"child":{"session_id":child,"execution_id":id,"generation":0}}))
        },
    )
}
fn owned(db: &Connection, sid: &str, id: &str, delegation: &str) -> WorkerResult<()> {
    if delegation.is_empty() || delegation.chars().count() > 512 {
        return Err(invalid());
    }
    let allowed=db.query_row("SELECT coalesce(parent_session_id=? AND owner_execution_id=?,0) FROM async_delegations WHERE delegation_id=?",params![sid,id,delegation],|r|r.get::<_,bool>(0)).optional()?.ok_or_else(||refuse("not_found"))?;
    if !allowed {
        return Err(refuse("permission_denied"));
    }
    Ok(())
}
pub fn pending_delegation_event(
    db: &Connection,
    sid: &str,
    id: &str,
    delegation: &str,
) -> WorkerResult<Option<Value>> {
    let raw:Option<String>=db.query_row("SELECT CASE WHEN delivery_state='pending' THEN event_json END FROM async_delegations WHERE delegation_id=? AND parent_session_id=? AND owner_execution_id=?",params![delegation,sid,id],|r|r.get(0)).optional()?.ok_or_else(||refuse("permission_denied"))?;
    Ok(raw.map(|s| serde_json::from_str(&s)).transpose()?)
}
pub fn persist_worker_delegation(
    conn: &mut Connection,
    op: &WorkerOperation,
    name: &str,
    p: &Value,
) -> WorkerResult<Value> {
    if !matches!(
        name,
        "delegation.claim"
            | "delegation.ack"
            | "delegation.drop"
            | "delegation.defer"
            | "delegation.release"
            | "delegation.unscheduled"
            | "delegation.read"
            | "delegation.child"
    ) {
        return Err(invalid());
    }
    apply_worker_receipt(conn, op, name, p, |db, sid, p| {
        let id = p["delegation_id"].as_str().ok_or_else(invalid)?;
        owned(db, sid, &op.execution_id.0, id)?;
        if name == "delegation.read" {
            fields(p, &["delegation_id"], &[])?;
            let raw:String=db.query_row("SELECT json_object('delegation_id',delegation_id,'origin_session',origin_session,'state',state,'dispatched_at',dispatched_at,'completed_at',completed_at,'delivery_state',delivery_state,'delivery_attempts',delivery_attempts,'origin_session_id',origin_session_id,'result',json(result_json)) FROM async_delegations WHERE delegation_id=?",[id],|r|r.get(0))?;
            return Ok(json!({"value":serde_json::from_str::<Value>(&raw)?}));
        }
        if name == "delegation.unscheduled" {
            fields(p, &["delegation_id"], &[])?;
            if db.execute("DELETE FROM async_delegations WHERE delegation_id=? AND state='running' AND result_json IS NULL",[id])?!=1{return Err(refuse("admission_conflict"))}
            return Ok(json!({"value":null}));
        }
        if name == "delegation.child" {
            fields(p, &["delegation_id", "entry"], &[])?;
            let idx = p["entry"]["task_index"].as_u64().ok_or_else(invalid)?;
            let raw: Option<String> = db.query_row(
                "SELECT result_json FROM async_delegations WHERE delegation_id=?",
                [id],
                |r| r.get(0),
            )?;
            let mut v: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}"))?;
            if !v.is_object() {
                return Err(invalid());
            }
            if v["results"].is_null() {
                v["results"] = json!([]);
            }
            let rows = v["results"].as_array_mut().ok_or_else(invalid)?;
            rows.retain(|r| r["task_index"].as_u64() != Some(idx));
            rows.push(p["entry"].clone());
            db.execute("UPDATE async_delegations SET result_json=?,updated_at=? WHERE delegation_id=? AND state='running'",params![v.to_string(),now(),id])?;
            return Ok(json!({"value":null}));
        }
        fields(p, &["delegation_id", "claim_id"], &[])?;
        let claim = p["claim_id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.chars().count() <= 512)
            .ok_or_else(invalid)?;
        let cap = DELEGATION_MAX_DELIVERY_ATTEMPTS;
        let changed = if name == "delegation.claim" {
            db.execute("UPDATE async_delegations SET delivery_state='dropped',updated_at=? WHERE delegation_id=? AND state!='running' AND delivery_state='pending' AND delivery_claim IS NULL AND delivery_attempts>=?",params![now(),id,cap])?;
            db.execute("UPDATE async_delegations SET delivery_claim=?1,delivery_claimed_at=?2,updated_at=?2,delivery_attempts=delivery_attempts+1 WHERE delegation_id=?3 AND state!='running' AND delivery_state='pending' AND delivery_claim IS NULL AND delivery_attempts<?4",params![claim,now(),id,cap])?
        } else {
            let action=match name{
                "delegation.ack"=>"delivery_state='delivered',delivered_at=?1",
                "delegation.drop"=>"delivery_state='dropped'",
                "delegation.defer"=>"delivery_attempts=MAX(0,delivery_attempts-1)",
                "delegation.release"=>"delivery_state=CASE WHEN delivery_attempts>=?4 THEN 'dropped' ELSE delivery_state END",
                _=>return Err(invalid()),
            };
            let sql=format!("UPDATE async_delegations SET {action},updated_at=?1,delivery_claim=NULL,delivery_claimed_at=NULL WHERE delegation_id=?2 AND delivery_state='pending' AND delivery_claim=?3");
            if name == "delegation.release" {
                db.execute(&sql, params![now(), id, claim, cap])?
            } else {
                db.execute(&sql, params![now(), id, claim])?
            }
        };
        Ok(json!({"value":changed==1}))
    })
}

crate::native::inputs::fields! {
    Event {
        completed_at,
        delegation_id,
        status,
        type_field ["type"],
    }
    Payload {
        delivery => "pending",
        refusal_receipt,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        task_index,
    }
    Item {
        task_index,
    }
}

crate::native::inputs::required! {
    Admission {
        generation,
        owner_epoch,
        principal_id,
        status,
        target_session_id,
    }
    Current {
        generation,
        owner_epoch,
        status,
        target_session_id,
    }
    Entry {
        task_index,
    }
    Event {
        delegation_id,
    }
    Member {
        admission_id,
    }
    Params {
        execution_id,
        generation,
        session_id,
    }
    Parent {
        profile_name,
    }
    Payload {
        claim_id,
        delegation_id,
        dispatched_at,
        entry,
        event,
        origin_session_id,
        origin_ui_session_id,
        parent_session_id,
        result,
        session_key,
    }
    Row {
        admission_id,
        adoption_digest,
        delivery_attempts,
        delivery_state,
        event_json,
        generation,
        owner_execution_id,
        parent_session_id,
        result_json,
        session_id,
        state,
    }
    Scope {
        epoch,
        execution_id,
        generation,
        require_exit,
        stop_generation,
    }
    Session {
        session_key,
        source,
    }
    Worker {
        generation,
        owner_epoch,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        delivery ["delivery"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Previous {
        results => [],
    }
}

crate::native::inputs::assign! {
    Handlers {
        set_dispatch ["dispatch"],
    }
}

crate::native::inputs::checks! {
    Event {
        type_is_not_async_delegation ["type"] ne => "async_delegation",
    }
    Payload {
        has_refusal_receipt ["refusal_receipt"] truthy,
    }
}
