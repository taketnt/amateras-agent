use super::session_worker::WorkerHost;
use super::session_worker_reservation::verified;
use crate::persistence::{
    authority::admissions::ResultRow,
    core::errors::AuthorityRefusal,
    workers::{
        delegations::{
            DelegationInput, ProbeRefused, WorkerDelegationLedger, WorkerDelegationPayload,
        },
        executions::WorkerOperation,
    },
};
use serde_json::{json, Value};
fn sent<T>(payload: &Value) -> DelegationInput<T> {
    DelegationInput::Raw(WorkerDelegationPayload {
        payload: payload.clone(),
    })
}
pub(super) fn persist_worker_delegation(
    repo: &impl WorkerDelegationLedger,
    host: &impl WorkerHost,
    op: &WorkerOperation,
    name: &str,
    p: &Value,
    pid: i64,
    birth: f64,
) -> ResultRow<Value> {
    let value = match name {
        "delegation.dispatch" => {
            let (started, refused) = match verified(host, pid, birth) {
                Ok(w) => (w.started_at, None),
                Err(e) => {
                    let reason = if matches!(e,crate::persistence::core::errors::PersistenceError::AuthorityRefusal(ref r) if r.reason=="worker_not_live")
                    {
                        ProbeRefused::WorkerNotLive
                    } else {
                        ProbeRefused::PermissionDenied
                    };
                    (None, Some(reason))
                }
            };
            if let Some(reason) =
                repo.dispatch_delegation(op, sent(p), pid, birth, started, refused)?
            {
                return Ok(json!({"refused":reason.as_str()}));
            }
            Value::Null
        }
        "delegation.complete" => {
            let id = p["event"]["delegation_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AuthorityRefusal::new("invalid_params"))?;
            repo.complete_delegation(op, sent(p), pid, birth)?;
            if let Some(mut event) = repo.pending_delegation_event(
                op.execution_id.clone(),
                op.session_id.clone(),
                id.into(),
            )? {
                event.insert("restored".into(), json!(true));
                host.publish_completion(Value::Object(event));
            }
            Value::Null
        }
        "delegation.child" => {
            repo.record_delegation_child(op, sent(p), pid, birth)?;
            Value::Null
        }
        "delegation.unscheduled" => {
            repo.withdraw_delegation(op, sent(p), pid, birth)?;
            Value::Null
        }
        "delegation.read" => {
            let r = repo.read_delegation(op, sent(p), pid, birth)?;
            json!({"delegation_id":r.delegation_id,"origin_session":r.origin_session,"state":r.state,"dispatched_at":r.dispatched_at,
                "completed_at":r.completed_at,"delivery_state":r.delivery_state,"delivery_attempts":r.delivery_attempts,"origin_session_id":r.origin_session_id,"result":r.result})
        }
        "delegation.claim" => json!(repo.claim_delegation_delivery(op, sent(p), pid, birth)?),
        "delegation.ack" => json!(repo.ack_delegation_delivery(op, sent(p), pid, birth)?),
        "delegation.drop" => json!(repo.drop_delegation_delivery(op, sent(p), pid, birth)?),
        "delegation.defer" => json!(repo.defer_delegation_delivery(op, sent(p), pid, birth)?),
        "delegation.release" => json!(repo.release_delegation_delivery(op, sent(p), pid, birth)?),
        _ => return Err(AuthorityRefusal::new("invalid_params").into()),
    };
    Ok(json!({"value":value}))
}

pub fn lookup_delivery(key: &str) -> Option<&'static str> {
    match key {
        "claim" => Some("claim_delegation_delivery"),
        "ack" => Some("ack_delegation_delivery"),
        "drop" => Some("drop_delegation_delivery"),
        "defer" => Some("defer_delegation_delivery"),
        "release" => Some("release_delegation_delivery"),
        _ => None,
    }
}

crate::native::inputs::required! {
    Params {
        birth,
        execution_id,
        operation,
        pid,
    }
}
