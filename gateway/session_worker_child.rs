use super::session_worker::WorkerHost;
use crate::persistence::{
    authority::admissions::ResultRow,
    core::errors::PersistenceError,
    workers::{
        delegations::{DelegationInput, WorkerDelegationPayload},
        executions::{
            ReserveChildOptions, WorkerExecutionId, WorkerExecutionRepository, WorkerOperation,
        },
        vocabulary::CHILD_SEPARATOR,
    },
};
use serde_json::{json, Value};
fn limit(section: &Value, key: &str, default: i64) -> i64 {
    let v = &section[key];
    v.as_i64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .unwrap_or(default)
        .max(1)
}
pub fn delegation_limits(config: &Value) -> (i64, i64) {
    let section = &config["delegation"];
    (
        limit(section, "max_concurrent_children", 10),
        limit(section, "max_spawn_depth", 1),
    )
}
pub(super) fn worker_child_request(
    repo: &impl WorkerExecutionRepository,
    host: &impl WorkerHost,
    op: &WorkerOperation,
    pid: i64,
    birth: f64,
    payload: &Value,
) -> ResultRow<Value> {
    let read = || -> ResultRow<(i64, i64)> {
        host.require_open()?;
        let mut sid = op.session_id.clone();
        if let Some((root, _)) = op.execution_id.0.split_once(CHILD_SEPARATOR) {
            if let Some(session) = repo.execution_session(WorkerExecutionId(root.into()))? {
                sid = session;
            }
        }
        let limits = delegation_limits(&host.config(&sid.0)?);
        host.require_open()?;
        Ok(limits)
    };
    let (refused, limits) = match read() {
        Ok(v) => (None, v),
        Err(PersistenceError::AuthorityRefusal(e)) => (Some(e.reason), (0, 0)),
        Err(e) => return Err(e),
    };
    let r = repo.reserve_child(
        op,
        ReserveChildOptions {
            secret: DelegationInput::Raw(WorkerDelegationPayload {
                payload: payload.clone(),
            }),
            profile_id: host.actor().profile_id.clone(),
            pid,
            birth,
            principal: host.actor().subject.clone(),
            max_concurrent_children: limits.0,
            max_spawn_depth: limits.1,
            refused,
        },
    )?;
    Ok(match r.child {
        Some(child) => {
            json!({"child":{"session_id":child.session_id.0,"execution_id":child.execution_id.0,"generation":child.generation.value()}})
        }
        None => json!({"refused":r.refused}),
    })
}

crate::hermes_cli::config::readers! {
    Config {
        delegation,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        delegation || {},
    }
}

crate::native::inputs::required! {
    Params {
        execution_id,
        payload,
        session_id,
    }
}
