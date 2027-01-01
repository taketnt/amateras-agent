//! Worker compression locks, cooldowns and recovery state.
use super::executions::WorkerOperation;
use super::executions::WorkerTurnLease;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::{conversation::messages::ConversationPeer, core::identity::SessionId};

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerCooldown {
    pub cooldown_until: f64,
    pub error: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerCooldownSnapshot {
    pub session_exists: bool,
    pub cooldown_until: Option<f64>,
    pub error: Option<String>,
}

pub trait WorkerCompressionRepository {
    fn acquire_compression_lock(
        &self,
        op: &WorkerOperation,
        lease: WorkerTurnLease,
    ) -> Result<bool, PersistenceError>;
    fn renew_compression_lock(
        &self,
        op: &WorkerOperation,
        lease: WorkerTurnLease,
    ) -> Result<bool, PersistenceError>;
    fn compression_lock_holder(
        &self,
        op: &WorkerOperation,
    ) -> Result<Option<String>, PersistenceError>;
    fn cleanup_compression_lock(
        &self,
        op: &WorkerOperation,
        target_session_id: SessionId,
        holder: String,
    ) -> Result<(), PersistenceError>;
    fn record_compression_cooldown(
        &self,
        op: &WorkerOperation,
        cooldown: WorkerCooldown,
    ) -> Result<(), PersistenceError>;
    fn restore_compression_cooldown(
        &self,
        op: &WorkerOperation,
        snapshot: WorkerCooldownSnapshot,
    ) -> Result<(), PersistenceError>;
    fn clear_compression_cooldown(&self, op: &WorkerOperation) -> Result<(), PersistenceError>;
    fn set_compression_fallback_streak(
        &self,
        op: &WorkerOperation,
        streak: i64,
    ) -> Result<(), PersistenceError>;
    fn set_compression_ineffective_count(
        &self,
        op: &WorkerOperation,
        count: i64,
    ) -> Result<(), PersistenceError>;
    fn set_compression_recovery_deadline(
        &self,
        op: &WorkerOperation,
        deadline: Option<f64>,
    ) -> Result<(), PersistenceError>;
    fn compression_watermark(&self, op: &WorkerOperation) -> Result<i64, PersistenceError>;
    fn reopen_orphaned_compression(&self, op: &WorkerOperation) -> Result<bool, PersistenceError>;
    fn compression_boundary(
        &self,
        op: &WorkerOperation,
        peer: ConversationPeer,
    ) -> Result<Option<i64>, PersistenceError>;
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerCooldown {
        cooldown_until,
        error => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    WorkerCooldownSnapshot {
        session_exists,
        cooldown_until => null,
        error => null,
    }
}
