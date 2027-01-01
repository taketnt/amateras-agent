//! Identity facts come from the trusted launcher, never from the claimed ancestry.
use crate::persistence::{
    authority::{
        admissions::{AdmissionId, ResultRow},
        vocabulary::OwnerRule,
    },
    core::{
        errors::AuthorityRefusal,
        fences::{AuthorityEpoch, ExecutionGeneration},
    },
    workers::executions::{
        AdmissionWorkerScope, ReserveForAdmissionOptions, WorkerExecutionRepository,
    },
};
use serde_json::Value;
pub const MAX_LAUNCHER_HOPS: usize = 3;
pub struct ProcessFacts {
    pub pid: i64,
    pub birth: f64,
    pub parents: Vec<i64>,
    pub running: bool,
    pub zombie: bool,
    pub same_user: bool,
    pub started_at: Option<i64>,
}
pub trait ProcessProbe {
    fn owner_pid(&self) -> i64;
    fn inspect(&self, pid: i64) -> Option<ProcessFacts>;
    fn require_open(&self) -> ResultRow<()>;
}
pub(super) fn verified(probe: &impl ProcessProbe, pid: i64, birth: f64) -> ResultRow<ProcessFacts> {
    if pid <= 0 || pid == probe.owner_pid() || !birth.is_finite() || birth < 0.0 {
        return Err(AuthorityRefusal::new("invalid_params").into());
    }
    let w = probe
        .inspect(pid)
        .ok_or_else(|| AuthorityRefusal::new("worker_not_live"))?;
    if w.pid != pid || w.birth != birth || !w.running || w.zombie || !w.same_user {
        return Err(AuthorityRefusal::new("permission_denied").into());
    }
    Ok(w)
}
pub fn verify_worker_identity(
    probe: &impl ProcessProbe,
    launcher: i64,
    hello: &Value,
) -> ResultRow<ProcessFacts> {
    let invalid = || AuthorityRefusal::new("invalid_worker_frame");
    if hello["type"] != "hello"
        || !hello["ancestors"]
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_i64))
    {
        return Err(invalid().into());
    }
    let pid = hello["pid"].as_i64().ok_or_else(invalid)?;
    let birth = hello["birth"].as_f64().ok_or_else(invalid)?;
    let parent = probe
        .inspect(launcher)
        .ok_or_else(|| AuthorityRefusal::new("worker_not_live"))?;
    if launcher <= 0
        || launcher != parent.pid
        || !parent.running
        || parent.zombie
        || !parent.same_user
        || parent.parents.first() != Some(&probe.owner_pid())
    {
        return Err(AuthorityRefusal::new("permission_denied").into());
    }
    let w = verified(probe, pid, birth)?;
    if (pid == launcher && w.birth != parent.birth)
        || (pid != launcher
            && !w
                .parents
                .iter()
                .take(MAX_LAUNCHER_HOPS)
                .any(|p| *p == launcher))
    {
        return Err(AuthorityRefusal::new("permission_denied").into());
    }
    Ok(w)
}
pub struct Reservation {
    pub epoch: AuthorityEpoch,
    pub admission_id: AdmissionId,
    pub principal_id: String,
    pub profile_id: String,
    pub owner: OwnerRule,
    pub worker_subject: Option<String>,
    pub detach_socket: Option<String>,
}
/// The local host issues one fresh worker-only nonce. Scope is never serialized to HTTP.
pub fn reserve_admission_worker(
    repo: &impl WorkerExecutionRepository,
    probe: &impl ProcessProbe,
    request: Reservation,
    launcher: i64,
    hello: &Value,
    issue_nonce: impl FnOnce() -> ResultRow<String>,
) -> ResultRow<AdmissionWorkerScope> {
    probe.require_open()?;
    let w = verify_worker_identity(probe, launcher, hello)?;
    let secret = issue_nonce()?;
    if !(32..=256).contains(&secret.len())
        || request.epoch.value() == 0
        || request.principal_id.is_empty()
        || request.profile_id.is_empty()
    {
        return Err(AuthorityRefusal::new("invalid_params").into());
    }
    probe.require_open()?;
    repo.reserve_for_admission(ReserveForAdmissionOptions {
        epoch: request.epoch,
        admission_id: request.admission_id,
        principal_id: request.principal_id,
        profile_id: request.profile_id,
        pid: w.pid,
        birth: w.birth,
        secret,
        owner: Some(request.owner),
        worker_subject: request.worker_subject,
        detach_socket: request.detach_socket,
    })
}
pub fn lose_admission_worker(
    repo: &impl WorkerExecutionRepository,
    id: AdmissionId,
    scope: &AdmissionWorkerScope,
    require_exit: bool,
    stop: Option<ExecutionGeneration>,
) -> ResultRow<()> {
    repo.lose_reservation(
        scope.epoch,
        id,
        scope.execution_id.clone(),
        scope.generation,
        require_exit,
        stop,
    )
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Scope {
        require_exit => false,
        stop_generation,
    }
}

crate::native::inputs::required! {
    Hello {
        ancestors,
        birth,
        pid,
    }
    Row {
        admission_id,
    }
    Scope {
        epoch,
        execution_id,
        generation,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Hello {
        ancestors,
        birth,
        pid,
        type_field ["type"],
    }
}

crate::native::inputs::checks! {
    Hello {
        type_is_not_hello ["type"] ne => "hello",
    }
}
