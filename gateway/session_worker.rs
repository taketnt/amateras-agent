//! Local, authenticated worker RPC. No process launching or credential forwarding.
use super::{
    session_contract::SessionActor,
    session_worker_child::worker_child_request,
    session_worker_delegation::persist_worker_delegation,
    session_worker_reservation::{verified, ProcessProbe},
};
use crate::persistence::{
    authority::{
        admissions::{Object, ResultRow},
        vocabulary::admission_fingerprint,
    },
    core::{
        errors::AuthorityRefusal,
        fences::{AuthorityEpoch, ExecutionGeneration},
        identity::SessionId,
    },
    workers::executions::*,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    sync::{LazyLock, Mutex},
};
pub trait WorkerHost: ProcessProbe {
    fn actor(&self) -> &SessionActor;
    fn profile_id(&self) -> &str;
    fn serving_epoch(&self) -> ResultRow<AuthorityEpoch>;
    fn authorize_session(&self, sid: &str) -> ResultRow<()>;
    fn config(&self, sid: &str) -> ResultRow<Value>;
    fn wake_after_worker(&self, sid: &str);
    fn publish_completion(&self, event: Value);
}
pub type FlightKey = (String, String, u64, i64);
static IN_FLIGHT: LazyLock<Mutex<BTreeSet<FlightKey>>> = LazyLock::new(Default::default);
struct Guard(FlightKey);
impl Drop for Guard {
    fn drop(&mut self) {
        IN_FLIGHT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}
pub fn receipt_in_flight(key: &FlightKey) -> bool {
    IN_FLIGHT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(key)
}
fn snapshot(r: &WorkerExecutionRecord) -> Value {
    json!({"execution_id":r.execution_id.0,"session_id":r.session_id.0,"kind":r.kind.as_str(),
        "owner_epoch":r.owner_epoch.value(),"generation":r.generation.value(),"status":r.status.as_str(),"last_sequence":r.last_sequence})
}
const SCOPE: [&str; 7] = [
    "profile_id",
    "session_id",
    "execution_id",
    "generation",
    "pid",
    "birth",
    "secret",
];
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
pub fn worker_request(
    repo: &impl WorkerExecutionRepository,
    host: &impl WorkerHost,
    sid: &str,
    operation: &str,
    p: &Value,
) -> ResultRow<Value> {
    let epoch = host.serving_epoch()?;
    let extra: &[&str] = match operation {
        "register" => &["kind"],
        "adopt" => &[],
        "persist" => &["epoch", "sequence", "operation", "payload"],
        _ => return Err(invalid().into()),
    };
    let values = p.as_object().ok_or_else(invalid)?;
    if values.len() != SCOPE.len() + extra.len()
        || !SCOPE.iter().chain(extra).all(|k| values.contains_key(*k))
    {
        return Err(invalid().into());
    }
    let actor = host.actor();
    if host.profile_id() != actor.profile_id
        || p["profile_id"] != host.profile_id()
        || p["session_id"] != sid
        || sid.is_empty()
    {
        return Err(AuthorityRefusal::new("profile_mismatch").into());
    }
    if actor.subject.is_empty()
        || actor.transport_id.is_empty()
        || !actor.capabilities.contains("worker:adopt")
    {
        return Err(AuthorityRefusal::new("permission_denied").into());
    }
    let pid = p["pid"].as_i64().ok_or_else(invalid)?;
    let birth = p["birth"].as_f64().ok_or_else(invalid)?;
    if !p["secret"]
        .as_str()
        .is_some_and(|s| (16..=256).contains(&s.len()))
    {
        return Err(invalid().into());
    }
    verified(host, pid, birth)?;
    let execution = WorkerExecutionId(
        p["execution_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?
            .into(),
    );
    let session = SessionId(sid.into());
    let generation = ExecutionGeneration::new(p["generation"].as_u64().ok_or_else(invalid)?);
    let origin = repo.claim_origin(execution.clone(), session.clone())?;
    let mut proof = Object::new();
    for key in SCOPE {
        proof.insert(key.into(), p[key].clone());
    }
    proof.insert("principal".into(), json!(actor.subject));
    proof.insert("session_id".into(), json!(origin.0));
    let claim = admission_fingerprint(&origin.0, &Value::Object(proof));
    if operation == "register" {
        host.require_open()?;
        host.authorize_session(sid)?;
        if host.serving_epoch()? != epoch {
            return Err(AuthorityRefusal::new("stale_epoch").into());
        }
        if p["kind"] != "compute" {
            return Err(AuthorityRefusal::new("unsupported_producer").into());
        }
        return Ok(snapshot(&repo.register(RegisterOptions {
            epoch,
            execution_id: execution,
            session_id: session,
            generation,
            kind: WorkerKind::Compute,
            adoption_secret: claim,
            require_idle: true,
        })?));
    }
    let (sequence, name, payload) = if operation == "persist" {
        if p["epoch"].as_u64() != Some(epoch.value()) {
            return Err(AuthorityRefusal::new("stale_epoch").into());
        }
        (
            p["sequence"].as_i64().ok_or_else(invalid)?,
            p["operation"].as_str().ok_or_else(invalid)?,
            p["payload"].as_object().ok_or_else(invalid)?.clone(),
        )
    } else {
        (0, "", Object::new())
    };
    let target = if name == "receipt.status" {
        repo.publication_target(
            execution.clone(),
            session.clone(),
            generation,
            0,
            String::new(),
            Object::new(),
        )?
    } else {
        repo.publication_target(
            execution.clone(),
            session.clone(),
            generation,
            sequence,
            name.into(),
            payload.clone(),
        )?
    };
    repo.verify_claim(execution.clone(), target, generation, claim.clone())?;
    if host.serving_epoch()? != epoch {
        return Err(AuthorityRefusal::new("stale_epoch").into());
    }
    if operation == "adopt" {
        let mut record = snapshot(&repo.adopt(epoch, execution, session, generation, claim)?);
        for key in [
            "dispatch_receipts",
            "publish_excluded_tail_ids",
            "compaction_prompt",
            "turn_clock",
        ] {
            record[key] = json!(true);
        }
        return Ok(record);
    }
    let key = |n| {
        (
            host.profile_id().to_owned(),
            execution.0.clone(),
            generation.value(),
            n,
        )
    };
    if name == "receipt.status" {
        let seq = p["payload"]["sequence"].as_i64().ok_or_else(invalid)?;
        return Ok(json!({"in_flight":receipt_in_flight(&key(seq))}));
    }
    let flight = key(sequence);
    if !IN_FLIGHT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(flight.clone())
    {
        return Err(AuthorityRefusal::new("receipt_in_flight").into());
    }
    let _guard = Guard(flight);
    let op = WorkerOperation {
        epoch,
        execution_id: execution,
        session_id: session,
        generation,
        sequence,
    };
    if name == "child.reserve" {
        return worker_child_request(repo, host, &op, pid, birth, &p["payload"]);
    }
    if name.starts_with("delegation.") {
        return persist_worker_delegation(repo, host, &op, name, &p["payload"], pid, birth);
    }
    let result = repo.persist_operation(&op, name.into(), payload)?;
    if name == "execution.finish" {
        host.wake_after_worker(sid);
    }
    Ok(Value::Object(result))
}

crate::native::inputs::fields! {
    Params {
        birth,
        payload => {},
        pid,
        profile_id,
        sequence => 0,
    }
}

crate::native::inputs::required! {
    Params {
        epoch,
        execution_id,
        generation,
        kind,
        operation,
        payload,
        sequence,
        session_id,
    }
}

crate::native::inputs::checks! {
    Params {
        operation_is_child_reserve ["operation"] eq => "child.reserve",
    }
}
