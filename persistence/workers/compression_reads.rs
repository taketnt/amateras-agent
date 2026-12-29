//! Fenced reads of compression history and lineage.
use super::executions::WorkerOperation;
use crate::persistence::authority::admissions::Object;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::core::identity::SessionId;

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerLineageView {
    pub readable_ids: Vec<SessionId>,
    pub lineage: Vec<SessionId>,
    pub root: SessionId,
    pub tip: SessionId,
    pub resume: SessionId,
    pub identity: (bool, String),
    pub tool_root: SessionId,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CompressionHistoryOptions {
    pub target_session_id: SessionId,
    pub include_ancestors: bool,
    pub include_inactive: bool,
    pub repair_alternation: bool,
    pub include_row_ids: bool,
    pub include_compacted: bool,
}

pub trait WorkerCompressionReads {
    fn compression_session_context(
        &self,
        op: &WorkerOperation,
        target_session_id: SessionId,
    ) -> Result<Object, PersistenceError>;
    fn compression_lineage_view(
        &self,
        op: &WorkerOperation,
        target_session_id: SessionId,
    ) -> Result<WorkerLineageView, PersistenceError>;
    fn compression_history(
        &self,
        op: &WorkerOperation,
        options: CompressionHistoryOptions,
    ) -> Result<Vec<Object>, PersistenceError>;
}
