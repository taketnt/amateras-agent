//! Gateway checks over lease- and generation-fenced SQLite operations.
use super::hosted_rooms::{clock, id, Rooms};
use crate::persistence::{
    gateway::hosted_rooms::*, sqlite::gateway::_hosted_rooms_common::invalid,
};
use crate::session_rules::hosted_rooms::canonical_json;
pub use crate::session_rules::hosted_tasks::{
    normalize_task_payload, validate_bound_task_manifest, MAX_RESULT_JSON_BYTES,
    MAX_RETAINED_TERMINAL_TASKS, NOT_REACHED_REASON, TERMINAL_TASK_RETENTION_SECONDS,
};
use serde_json::Value;
fn window(now: f64, ttl: f64) -> RoomResult<Option<f64>> {
    if ttl <= 0.0 || !(now + ttl).is_finite() {
        return Err(invalid("invalid lease window"));
    }
    clock(now)
}
fn check(identity: &HostedTaskIdentity, lease: &DriverLease, cancel: i64) -> RoomResult<()> {
    if identity.room_id() != lease.room_id || cancel < 0 {
        return Err(invalid("room or generation mismatch"));
    }
    Ok(())
}
pub enum CancelPhase {
    Cancel,
    Begin,
    Complete,
}
pub enum Requeue {
    Indeterminate,
    Deferred,
    Reopen,
}
impl Rooms<'_> {
    pub fn acquire_lease(
        &self,
        room: &str,
        gateway: &str,
        epoch: i64,
        process: &str,
        ttl: f64,
        now: f64,
    ) -> RoomResult<DriverLease> {
        if epoch <= 0 {
            return Err(invalid("invalid authority epoch"));
        }
        self.store.acquire_lease(AcquireLeaseRequest {
            placement: self.placement,
            room_id: &id(room, "room_id")?,
            gateway_id: &id(gateway, "gateway_id")?,
            authority_epoch: epoch,
            process_generation: &id(process, "process_generation")?,
            ttl_seconds: ttl,
            now: window(now, ttl)?,
        })
    }
    pub fn renew_lease(&self, lease: &DriverLease, ttl: f64, now: f64) -> RoomResult<DriverLease> {
        self.store
            .renew_lease(lease, self.placement, ttl, window(now, ttl)?)
    }
    pub fn release_lease(&self, lease: &DriverLease, now: f64) -> RoomResult<LeaseRelease> {
        self.store.release_lease(lease, self.placement, clock(now)?)
    }
    pub fn admit_task(
        &self,
        identity: &HostedTaskIdentity,
        payload: &Value,
        now: f64,
    ) -> RoomResult<Object> {
        let (clean, _, _) = normalize_task_payload(payload).map_err(invalid)?;
        self.store.admit_task(
            identity,
            self.placement,
            clean.as_object().ok_or_else(|| invalid("invalid task"))?,
            clock(now)?,
        )
    }
    pub fn start_task(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        cancel: i64,
        now: f64,
    ) -> RoomResult<TaskAttempt> {
        check(identity, lease, cancel)?;
        self.store
            .start_task(identity, lease, self.placement, cancel, clock(now)?)
    }
    pub fn settle_task(
        &self,
        attempt: &TaskAttempt,
        settlement: &str,
        status: TerminalStatus,
        result: &Value,
        now: f64,
    ) -> RoomResult<Object> {
        check(&attempt.identity, &attempt.lease, attempt.cancel_generation)?;
        canonical_json(result, "result", MAX_RESULT_JSON_BYTES, true).map_err(invalid)?;
        self.store.settle_task(SettleTaskRequest {
            attempt,
            placement: self.placement,
            settlement_id: &id(settlement, "settlement_id")?,
            status,
            result,
            now: clock(now)?,
            allow_expired_lease: false,
        })
    }
    pub fn settle_stopping_task(
        &self,
        request: SettleStoppingTaskRequest<'_>,
    ) -> RoomResult<Object> {
        check(
            request.identity,
            request.lease,
            request.expected_cancel_generation,
        )?;
        if self.placement != request.placement || request.expected_execution_generation < 1 {
            return Err(invalid("invalid task fence"));
        }
        id(request.settlement_id, "settlement_id")?;
        canonical_json(request.result, "result", MAX_RESULT_JSON_BYTES, true).map_err(invalid)?;
        if let Some(t) = request.now {
            clock(t)?;
        }
        self.store.settle_stopping_task(request)
    }
    pub fn resolve_indeterminate_task(
        &self,
        request: ResolveIndeterminateTaskRequest<'_>,
    ) -> RoomResult<Object> {
        check(
            request.identity,
            request.lease,
            request.expected_cancel_generation,
        )?;
        if self.placement != request.placement || request.expected_execution_generation < 1 {
            return Err(invalid("invalid task fence"));
        }
        id(request.settlement_id, "settlement_id")?;
        canonical_json(request.result, "result", MAX_RESULT_JSON_BYTES, true).map_err(invalid)?;
        if let Some(t) = request.now {
            clock(t)?;
        }
        self.store.resolve_indeterminate_task(request)
    }
    pub fn requeue(
        &self,
        identity: &HostedTaskIdentity,
        lease: &DriverLease,
        execution: i64,
        cancel: i64,
        mode: Requeue,
        now: f64,
    ) -> RoomResult<Object> {
        check(identity, lease, cancel)?;
        if execution < 1 {
            return Err(invalid("invalid execution generation"));
        }
        let stamp = clock(now)?;
        match mode {
            Requeue::Indeterminate => self.store.requeue_indeterminate_task(
                identity,
                lease,
                self.placement,
                execution,
                cancel,
                stamp,
            ),
            Requeue::Deferred => self.store.requeue_deferred_task(
                identity,
                lease,
                self.placement,
                execution,
                cancel,
                stamp,
            ),
            Requeue::Reopen => self.store.reopen_deferred_task(
                identity,
                lease,
                self.placement,
                execution,
                cancel,
                stamp,
            ),
        }
    }
    pub fn cancel_task(
        &self,
        identity: &HostedTaskIdentity,
        cancel_id: &str,
        cancel: i64,
        phase: CancelPhase,
        now: f64,
    ) -> RoomResult<Object> {
        if cancel < 0 {
            return Err(invalid("invalid cancellation generation"));
        }
        let cid = id(cancel_id, "cancel_id")?;
        let stamp = clock(now)?;
        match phase {
            CancelPhase::Cancel => {
                self.store
                    .cancel_task(identity, self.placement, &cid, cancel, stamp)
            }
            CancelPhase::Begin => {
                self.store
                    .begin_task_cancel(identity, self.placement, &cid, cancel, stamp)
            }
            CancelPhase::Complete => {
                self.store
                    .complete_task_cancel(identity, self.placement, &cid, cancel, stamp)
            }
        }
    }
    pub fn recover_room(&self, lease: &DriverLease, now: f64) -> RoomResult<RoomRecovery> {
        self.store.recover_room(lease, self.placement, clock(now)?)
    }
    pub fn mark_attempt_indeterminate(
        &self,
        attempt: &TaskAttempt,
        lease: &DriverLease,
        now: f64,
    ) -> RoomResult<()> {
        check(&attempt.identity, lease, attempt.cancel_generation)?;
        self.store
            .mark_attempt_indeterminate(attempt, lease, self.placement, clock(now)?)
    }
    pub fn get_task(&self, identity: &HostedTaskIdentity) -> RoomResult<Object> {
        self.store.get_task(identity, self.placement)
    }
    pub fn get_task_for_turn(&self, identity: &HostedTaskIdentity) -> RoomResult<Option<Object>> {
        self.store.get_task_for_turn(identity, self.placement)
    }
    pub fn list_tasks(&self, room: &str, status: Option<TaskStatus>) -> RoomResult<Vec<Object>> {
        self.store
            .list_tasks(self.placement, &id(room, "room_id")?, status)
    }
    pub fn task_by_id(&self, room: &str, task: &str) -> RoomResult<Option<Object>> {
        self.store
            .task_by_id(self.placement, &id(room, "room_id")?, &id(task, "task_id")?)
    }
    pub fn unpublished_tasks(&self, room: &str) -> RoomResult<Vec<Object>> {
        self.store
            .unpublished_tasks(self.placement, &id(room, "room_id")?)
    }
    pub fn room_task_summary(&self, room: &str, statuses: &[String]) -> RoomResult<TaskSummary> {
        if statuses
            .iter()
            .any(|s| !TASK_STATUSES.contains(&s.as_str()))
        {
            return Err(invalid("invalid task status"));
        }
        self.store
            .room_task_summary(self.placement, &id(room, "room_id")?, statuses)
    }
    pub fn prune_published_terminal_tasks(&self, room: &str, now: f64) -> RoomResult<i64> {
        self.store.prune_published_terminal_tasks(
            self.placement,
            &id(room, "room_id")?,
            clock(now)?,
            TERMINAL_TASK_RETENTION_SECONDS as f64,
            MAX_RETAINED_TERMINAL_TASKS as i64,
        )
    }
}
