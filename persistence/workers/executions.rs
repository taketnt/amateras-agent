//! Worker execution ownership, registration and child reservations.
use super::{
    compaction::WorkerCompactionVerbs,
    compression::WorkerCompressionRepository,
    compression_reads::WorkerCompressionReads,
    delegations::{DelegationInput, WorkerDelegationLedger},
    receipts::WorkerReceiptReads,
    sessions::WorkerSessionVerbs,
};
use crate::persistence::authority::admissions::Object;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::core::fences::ExecutionGeneration;
use crate::persistence::core::identity::SessionId;
use crate::persistence::{
    authority::{admissions::AdmissionId, vocabulary::OwnerRule},
    core::fences::AuthorityEpoch,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WorkerExecutionId(pub String);
/// Receipt identity and ownership fences checked together by each write.

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerOperation {
    pub epoch: AuthorityEpoch,
    pub execution_id: WorkerExecutionId,
    pub session_id: SessionId,
    pub generation: ExecutionGeneration,
    pub sequence: i64,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum DetachedStatus {
    Alive,
    Dead,
    Unverified,
    Missing,
}

impl DetachedStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alive => "alive",
            Self::Dead => "dead",
            Self::Unverified => "unverified",
            Self::Missing => "missing",
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum WorkerKind {
    Cron,
    Child,
    Compute,
    Kanban,
}

impl WorkerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cron => "cron",
            Self::Child => "child",
            Self::Compute => "compute",
            Self::Kanban => "kanban",
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum WorkerStatus {
    Registered,
    Running,
    Unknown,
    Terminal,
}

impl WorkerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Running => "running",
            Self::Unknown => "unknown",
            Self::Terminal => "terminal",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerExecutionRecord {
    pub execution_id: WorkerExecutionId,
    pub session_id: SessionId,
    pub kind: WorkerKind,
    pub owner_epoch: AuthorityEpoch,
    pub generation: ExecutionGeneration,
    pub status: WorkerStatus,
    pub last_sequence: i64,
}

#[derive(Clone, PartialEq)]
pub struct AdmissionWorkerScope {
    pub profile_id: String,
    pub session_id: SessionId,
    pub execution_id: WorkerExecutionId,
    pub generation: ExecutionGeneration,
    pub pid: i64,
    pub birth: f64,
    pub secret: String,
    pub epoch: AuthorityEpoch,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ChildExecution {
    pub session_id: SessionId,
    pub execution_id: WorkerExecutionId,
    pub generation: ExecutionGeneration,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct ChildReservation {
    pub refused: Option<String>,
    pub child: Option<ChildExecution>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct DetachedWorkerReservation {
    pub admission_id: AdmissionId,
    pub execution_id: WorkerExecutionId,
    pub session_id: SessionId,
    pub generation: ExecutionGeneration,
    pub pid: i64,
    pub birth: f64,
    pub socket: String,
    pub stop_generation: Option<ExecutionGeneration>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct DetachedWorkerHold {
    pub admission_id: AdmissionId,
    pub execution_id: WorkerExecutionId,
    pub session_id: SessionId,
    pub target_session_id: SessionId,
    pub generation: ExecutionGeneration,
    pub pid: i64,
    pub birth: f64,
    pub socket: String,
    pub first_detected_at: f64,
    pub check_deadline_at: f64,
    pub stop_generation: Option<ExecutionGeneration>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct DetachedHoldVerdict {
    pub status: DetachedStatus,
    pub reservation: Option<DetachedWorkerReservation>,
    pub check_window_expired: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct WorkerMainUsage {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    pub api_call_count: Option<i64>,
    pub model: Option<String>,
    pub absolute: Option<bool>,
    pub task: Option<String>,
    pub source: Option<String>,
    pub prompt_cache_clock: Option<String>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct WorkerAuxiliaryUsage {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    pub api_call_count: Option<i64>,
    pub model: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerTurnLease {
    pub holder: String,
    pub ttl_seconds: f64,
}

#[derive(Clone, PartialEq)]
pub struct RegisterOptions {
    pub epoch: AuthorityEpoch,
    pub execution_id: WorkerExecutionId,
    pub session_id: SessionId,
    pub generation: ExecutionGeneration,
    pub kind: WorkerKind,
    pub adoption_secret: String,
    pub require_idle: bool,
}

#[derive(Clone, PartialEq)]
pub struct ReserveForAdmissionOptions {
    pub epoch: AuthorityEpoch,
    pub admission_id: AdmissionId,
    pub principal_id: String,
    pub profile_id: String,
    pub pid: i64,
    pub birth: f64,
    pub secret: String,
    pub owner: Option<OwnerRule>,
    pub worker_subject: Option<String>,
    pub detach_socket: Option<String>,
}

#[derive(Clone, PartialEq)]
pub struct ReserveChildOptions {
    pub secret: DelegationInput<String>,
    pub profile_id: String,
    pub pid: i64,
    pub birth: f64,
    pub principal: String,
    pub max_concurrent_children: i64,
    pub max_spawn_depth: i64,
    pub refused: Option<String>,
}

pub trait WorkerExecutionRepository:
    WorkerSessionVerbs
    + WorkerCompressionRepository
    + WorkerCompactionVerbs
    + WorkerCompressionReads
    + WorkerDelegationLedger
    + WorkerReceiptReads
{
    fn detached_reservations(
        &self,
        epoch: AuthorityEpoch,
    ) -> Result<Vec<DetachedWorkerReservation>, PersistenceError>;
    fn detached_holds(
        &self,
        epoch: AuthorityEpoch,
    ) -> Result<Vec<DetachedWorkerHold>, PersistenceError>;
    fn recheck_detached_hold(
        &self,
        epoch: AuthorityEpoch,
        execution_id: WorkerExecutionId,
    ) -> Result<DetachedHoldVerdict, PersistenceError>;
    fn record_hold_stop(
        &self,
        epoch: AuthorityEpoch,
        execution_id: WorkerExecutionId,
        generation: ExecutionGeneration,
    ) -> Result<bool, PersistenceError>;
    fn register(&self, options: RegisterOptions)
        -> Result<WorkerExecutionRecord, PersistenceError>;
    fn adopt(
        &self,
        epoch: AuthorityEpoch,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
        generation: ExecutionGeneration,
        adoption_secret: String,
    ) -> Result<WorkerExecutionRecord, PersistenceError>;
    fn reserve_for_admission(
        &self,
        options: ReserveForAdmissionOptions,
    ) -> Result<AdmissionWorkerScope, PersistenceError>;
    fn lose_reservation(
        &self,
        epoch: AuthorityEpoch,
        admission_id: AdmissionId,
        execution_id: WorkerExecutionId,
        generation: ExecutionGeneration,
        require_exit: bool,
        stop_generation: Option<ExecutionGeneration>,
    ) -> Result<(), PersistenceError>;
    fn reserve_child(
        &self,
        op: &WorkerOperation,
        options: ReserveChildOptions,
    ) -> Result<ChildReservation, PersistenceError>;
    fn persist_operation(
        &self,
        op: &WorkerOperation,
        operation: String,
        payload: Object,
    ) -> Result<Object, PersistenceError>;
    fn finish(&self, op: &WorkerOperation) -> Result<(), PersistenceError>;
    fn record_usage(
        &self,
        op: &WorkerOperation,
        usage: WorkerMainUsage,
    ) -> Result<(), PersistenceError>;
    fn record_auxiliary_usage(
        &self,
        op: &WorkerOperation,
        task: String,
        usage: WorkerAuxiliaryUsage,
    ) -> Result<(), PersistenceError>;
    fn acquire_turn_lease(
        &self,
        op: &WorkerOperation,
        lease: WorkerTurnLease,
    ) -> Result<bool, PersistenceError>;
    fn renew_turn_lease(
        &self,
        op: &WorkerOperation,
        lease: WorkerTurnLease,
    ) -> Result<bool, PersistenceError>;
    fn cleanup_turn_lease(
        &self,
        op: &WorkerOperation,
        target_session_id: SessionId,
        holder: String,
    ) -> Result<(), PersistenceError>;
    fn verify_claim(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
        generation: ExecutionGeneration,
        adoption_secret: String,
    ) -> Result<WorkerExecutionRecord, PersistenceError>;
    fn execution_session(
        &self,
        execution_id: WorkerExecutionId,
    ) -> Result<Option<SessionId>, PersistenceError>;
    fn has_live_worker(&self) -> Result<bool, PersistenceError>;
}
pub const UNVERIFIED_CHECK_OFFSETS_S: &[f64] = &[0., 1., 3., 7., 15., 30.];

impl WorkerExecutionRecord {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.last_sequence < 0 {
            return Err("WorkerExecutionRecord.last_sequence must be >= 0");
        }
        Ok(())
    }
}

impl WorkerTurnLease {
    pub fn new(holder: String) -> Self {
        Self {
            holder,
            ttl_seconds: 300.,
        }
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerTurnLease {
        holder,
        ttl_seconds => 300.0,
    }
}

crate::native::records::labels! {
    WorkerKind {
        Cron => "cron",
        Child => "child",
        Compute => "compute",
        Kanban => "kanban",
    }
}

crate::native::records::labels! {
    WorkerStatus {
        Registered => "registered",
        Running => "running",
        Unknown => "unknown",
        Terminal => "terminal",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_sequence_starts_at_zero() {
        let mut r = WorkerExecutionRecord {
            execution_id: WorkerExecutionId("x".into()),
            session_id: "s".into(),
            kind: WorkerKind::Child,
            owner_epoch: AuthorityEpoch::new(1),
            generation: ExecutionGeneration::new(1),
            status: WorkerStatus::Registered,
            last_sequence: 0,
        };
        assert!(r.validate().is_ok());
        r.last_sequence = -1;
        assert!(r.validate().is_err());
        assert_eq!(WorkerTurnLease::new("x".into()).ttl_seconds, 300.);
    }
}
