//! Read-only worker receipt streams.
use super::executions::WorkerExecutionId;
use crate::persistence::authority::admissions::Object;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::core::fences::ExecutionGeneration;
use crate::persistence::core::identity::SessionId;

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerToolDispatch {
    pub execution_id: WorkerExecutionId,
    pub session_id: SessionId,
    pub generation: ExecutionGeneration,
    pub sequence: i64,
    pub tool_call_id: String,
    pub tool_name: String,
    pub dispatched_at: f64,
}

pub trait WorkerReceiptReads {
    fn claim_origin(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
    ) -> Result<SessionId, PersistenceError>;
    fn publication_target(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
        generation: ExecutionGeneration,
        sequence: i64,
        operation: String,
        payload: Object,
    ) -> Result<SessionId, PersistenceError>;
    fn tool_dispatches(
        &self,
        session_id: SessionId,
    ) -> Result<Vec<WorkerToolDispatch>, PersistenceError>;
}
