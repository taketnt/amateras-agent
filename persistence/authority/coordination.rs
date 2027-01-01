//! Cross-process coordination contract.
use super::admissions::Object;
use crate::persistence::core::{
    errors::PersistenceError,
    identity::{DelegationId, JsonValue, SessionId},
};
use std::collections::HashSet;
macro_rules! labels {
 ($name:ident {$($variant:ident=>$label:literal),+})=>{
 #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
 pub enum $name{$($variant),+}
 impl $name {pub const fn as_str(self)->&'static str { match self { $(Self::$variant=>$label),+ } }}
 impl std::str::FromStr for $name {type Err=&'static str; fn from_str(s:&str)->Result<Self,Self::Err>{match s{$($label=>Ok(Self::$variant),)+_=>Err(concat!("invalid ",stringify!($name)))}}}
 };
}
use super::subagents::{SubagentLedger, SubagentLimits, SubagentRecovery};
labels!(CompletionDelivery{Pending=>"pending",Delivered=>"delivered"});
pub const TURN_LEASE_SWEEP_GRACE_SECONDS: f64 = 86400.0;
pub const DELEGATION_MAX_DELIVERY_ATTEMPTS: i64 = 8;
pub const DELEGATION_CLAIM_STALE_SECONDS: f64 = 300.0;
pub const DELEGATION_REPLAY_MAX_AGE_SECONDS: f64 = 172800.0;
pub const DELEGATION_ORPHAN_STALE_SECONDS: f64 = 60.0;
pub const DELEGATION_RETENTION_SECONDS: i64 = 604800;
pub const DELEGATION_MAX_RETAINED_TERMINAL: i64 = 50;
pub const DELEGATION_MAX_DURABLE_PENDING: i64 = 1000;
pub const DELEGATION_FAILURE_WINDOW_SECONDS: f64 = 86400.0;
pub const DELEGATION_ORIGIN_SOURCES: &[&str] = &["cli", "tui", "gui", "tool", "oneshot"];
pub const DELEGATION_COMPLETION_STATUSES: &[&str] =
    &["completed", "error", "interrupted", "stalled", "unknown"];
pub const COMPLETION_DELIVERIES: &[&str] = &["pending", "delivered"];
pub const DELEGATION_TASK_FIELDS: &[&str] = &[
    "goal",
    "goals",
    "context",
    "toolsets",
    "role",
    "model",
    "is_batch",
    "task_indexes",
    "call_task_indexes",
    "inline",
];
pub const DELEGATION_TASK_KEYS: &[&str] = DELEGATION_TASK_FIELDS;
pub const DELEGATION_ROUTE_KEYS: &[(&str, &str)] = &[
    ("session_key", "origin_session"),
    ("parent_session_id", "parent_session_id"),
    ("origin_ui_session_id", "origin_ui_session_id"),
    ("origin_session_id", "origin_session_id"),
];
pub const DELEGATION_EVENT_KEYS: &[&str] = &[
    "goal",
    "goals",
    "context",
    "toolsets",
    "role",
    "model",
    "is_batch",
    "task_indexes",
    "call_task_indexes",
    "inline",
    "session_key",
    "parent_session_id",
    "origin_ui_session_id",
    "origin_session_id",
    "type",
    "delegation_id",
    "status",
    "completed_at",
    "dispatched_at",
    "summary",
    "error",
    "api_calls",
    "duration_seconds",
    "total_duration_seconds",
    "results",
    "live_transcripts",
    "group",
    "exit_reason",
    "stalled_after_quiet_seconds",
    "stall_threshold_seconds",
    "stall_phase",
    "stall_grace_seconds",
];
pub const OBLIGATION_MAX_ATTEMPTS: i64 = 3;
pub const OBLIGATION_STALE_AFTER_SECONDS: i64 = 86400;
pub const OBLIGATION_RETENTION_SECONDS: i64 = 604800;
pub const OBLIGATION_MAX_ROWS: i64 = 500;
pub const OBLIGATION_RECONNECTED_MARKER: &str="♻️ Recovered reply — the messaging platform reconnected after the original delivery failed, so this may be a duplicate:\n\n";
pub const OBLIGATION_FLOOD_MARKER: &str="♻️ Recovered reply — the messaging platform's rate limit refused the original, so part of it may already have arrived above:\n\n";
labels!(HandoffStatus{Pending=>"pending",Running=>"running",Completed=>"completed",Failed=>"failed"});
#[derive(Clone, Debug, PartialEq)]
pub struct HandoffState {
    pub state: HandoffStatus,
    pub platform: Option<String>,
    pub error: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PendingHandoff {
    pub session_id: SessionId,
    pub platform: Option<String>,
    pub title: Option<String>,
    pub started_at: f64,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OwnerStamp {
    pub pid: i64,
    pub started_at: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RecordedOwner {
    pub pid: Option<i64>,
    pub started_at: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct OrphanCompletion {
    pub delegation_id: DelegationId,
    pub owner: RecordedOwner,
    pub updated_at: f64,
}
labels!(DelegationState{Running=>"running",Stalling=>"stalling",Completed=>"completed",Error=>"error",Failed=>"failed",Failure=>"failure",Timeout=>"timeout",Interrupted=>"interrupted",Stalled=>"stalled",Unknown=>"unknown"});
labels!(DeliveryState{Pending=>"pending",Delivered=>"delivered",Dropped=>"dropped"});
#[derive(Clone, Debug, PartialEq)]
pub struct DelegationRecordInput {
    pub delegation_id: DelegationId,
    pub origin_session: String,
    pub state: String,
    pub dispatched_at: f64,
    pub completed_at: Option<f64>,
    pub result: Option<JsonValue>,
    pub delivery_state: DeliveryState,
    pub delivery_attempts: i64,
    pub origin_session_id: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PendingCompletion {
    pub delegation_id: DelegationId,
    pub event: JsonValue,
    pub completed_at: Option<f64>,
    pub dispatched_at: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct InflightDelegation {
    pub delegation_id: DelegationId,
    pub origin_session: String,
    pub origin_ui_session_id: String,
    pub parent_session_id: Option<SessionId>,
    pub dispatched_at: f64,
    pub owner_pid: Option<i64>,
    pub owner_started_at: Option<i64>,
    pub task: JsonValue,
    pub origin_session_id: String,
    pub result: Option<JsonValue>,
    pub state: String,
    pub updated_at: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DelegationRecovery {
    pub delegation_id: DelegationId,
    pub expected_state: String,
    pub expected_updated_at: f64,
    pub completed_at: f64,
    pub event: JsonValue,
    pub result: JsonValue,
    pub delivery: CompletionDelivery,
    pub cancelled_error: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct FinishedDelegationRow {
    pub delegation_id: DelegationId,
    pub state: String,
    pub dispatched_at: f64,
    pub completed_at: Option<f64>,
    pub task: JsonValue,
    pub result: JsonValue,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ClaimedObligation {
    pub obligation_id: String,
    pub session_key: String,
    pub platform: String,
    pub chat_id: String,
    pub thread_id: Option<String>,
    pub content: String,
    pub profile: String,
    pub attempts: i64,
    pub needs_marker: bool,
    pub marker: Option<String>,
    pub runtime_recovery: bool,
    pub last_error: Option<String>,
    pub adopted: bool,
    pub not_before: Option<f64>,
    pub routing_metadata: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct FailedObligationRow {
    pub platform: String,
    pub adapter_profile: Option<String>,
    pub updated_at: f64,
    pub last_error: Option<String>,
    pub attempts: i64,
    pub created_at: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RetryCandidate {
    pub obligation_id: String,
    pub updated_at: f64,
    pub last_error: Option<String>,
    pub attempts: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct RetryDue {
    pub obligation_id: String,
    pub updated_at: f64,
    pub last_error: Option<String>,
    pub attempts: i64,
    pub not_before: f64,
}
pub trait CoordinationRepository: SubagentLedger {
    fn try_acquire_compression_lock(
        &self,
        session_id: &SessionId,
        holder: &str,
        ttl_seconds: f64,
    ) -> Result<bool, PersistenceError>;
    fn refresh_compression_lock(
        &self,
        session_id: &SessionId,
        holder: &str,
        ttl_seconds: f64,
    ) -> Result<bool, PersistenceError>;
    fn release_compression_lock(
        &self,
        session_id: &SessionId,
        holder: &str,
    ) -> Result<(), PersistenceError>;
    fn try_acquire_turn_lease(
        &self,
        session_id: &SessionId,
        holder: &str,
        ttl_seconds: f64,
        patience_s: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn refresh_turn_lease(
        &self,
        session_id: &SessionId,
        holder: &str,
        ttl_seconds: f64,
        patience_s: Option<f64>,
    ) -> Result<bool, PersistenceError>;
    fn release_turn_lease(
        &self,
        session_id: &SessionId,
        holder: &str,
    ) -> Result<(), PersistenceError>;
    fn increment_hygiene_failure_streak(&self, session_key: &str) -> Result<i64, PersistenceError>;
    fn reset_hygiene_failure_streak(&self, session_key: &str) -> Result<(), PersistenceError>;
    fn request_handoff(
        &self,
        session_id: &SessionId,
        platform: &str,
        require_settled: bool,
    ) -> Result<bool, PersistenceError>;
    fn check_handoff_settled(&self, session_id: &SessionId) -> Result<(), PersistenceError>;
    fn claim_handoff(&self, session_id: &SessionId) -> Result<bool, PersistenceError>;
    fn complete_handoff(&self, session_id: &SessionId) -> Result<(), PersistenceError>;
    fn fail_handoff(
        &self,
        session_id: &SessionId,
        error: &str,
        only_states: Option<Vec<HandoffStatus>>,
    ) -> Result<bool, PersistenceError>;
    fn reclaim_stale_running_handoffs(
        &self,
        error: &str,
    ) -> Result<Vec<SessionId>, PersistenceError>;
    #[allow(clippy::too_many_arguments)]
    fn record_delegation_dispatch(
        &self,
        delegation_id: &DelegationId,
        origin_session: &str,
        origin_ui_session_id: &str,
        parent_session_id: Option<&SessionId>,
        dispatched_at: f64,
        owner: &OwnerStamp,
        task: &JsonValue,
        origin_session_id: &str,
        siblings: &[(DelegationId, JsonValue)],
    ) -> Result<(), PersistenceError>;
    fn prune_delegation_ledger(&self) -> Result<(), PersistenceError>;
    fn record_delegation_completion(
        &self,
        delegation_id: &DelegationId,
        state: &str,
        completed_at: f64,
        event: &JsonValue,
        result: &JsonValue,
        delivery: CompletionDelivery,
    ) -> Result<Option<DeliveryState>, PersistenceError>;
    fn record_unit_child(
        &self,
        delegation_id: &DelegationId,
        entry: &Object,
    ) -> Result<Option<DeliveryState>, PersistenceError>;
    fn recover_abandoned_delegations(
        &self,
        recoveries: &[DelegationRecovery],
        subagent_recoveries: &[SubagentRecovery],
        limits: Option<&SubagentLimits>,
    ) -> Result<i64, PersistenceError>;
    fn take_replayable_completions(&self) -> Result<Vec<PendingCompletion>, PersistenceError>;
    fn sweep_orphaned_completions(
        &self,
        now: f64,
        exclude_ids: &HashSet<DelegationId>,
        dead_owners: &HashSet<RecordedOwner>,
        lost_ids: &HashSet<DelegationId>,
    ) -> Result<Vec<PendingCompletion>, PersistenceError>;
    fn claim_delivery(
        &self,
        delegation_id: &DelegationId,
        claim_id: &str,
    ) -> Result<bool, PersistenceError>;
    fn release_delivery(
        &self,
        delegation_id: &DelegationId,
        claim_id: &str,
    ) -> Result<bool, PersistenceError>;
    fn defer_delivery(
        &self,
        delegation_id: &DelegationId,
        claim_id: &str,
    ) -> Result<bool, PersistenceError>;
    fn drop_delivery(
        &self,
        delegation_id: &DelegationId,
        claim_id: &str,
    ) -> Result<bool, PersistenceError>;
    fn complete_delivery(
        &self,
        delegation_id: &DelegationId,
        claim_id: &str,
    ) -> Result<bool, PersistenceError>;
    fn mark_delegation_delivered(
        &self,
        delegation_id: &DelegationId,
    ) -> Result<bool, PersistenceError>;
    fn reopen_admitted_completion(
        &self,
        delegation_id: &DelegationId,
    ) -> Result<Option<PendingCompletion>, PersistenceError>;
    fn delete_unscheduled_delegation(
        &self,
        delegation_id: &DelegationId,
        registration_id: &str,
    ) -> Result<(), PersistenceError>;
    #[allow(clippy::too_many_arguments)]
    fn record_delivery_obligation(
        &self,
        obligation_id: &str,
        session_key: &str,
        platform: &str,
        chat_id: &str,
        thread_id: Option<&str>,
        content: &str,
        adapter_profile: Option<&str>,
        owner: &OwnerStamp,
        routing_metadata: Option<&str>,
    ) -> Result<(), PersistenceError>;
    #[allow(clippy::too_many_arguments)]
    fn record_crash_left_reply(
        &self,
        obligation_id: &str,
        session_key: &str,
        platform: &str,
        chat_id: &str,
        thread_id: Option<&str>,
        content: &str,
        since: f64,
        adapter_profile: Option<&str>,
    ) -> Result<(), PersistenceError>;
    fn mark_obligation_attempting(&self, obligation_id: &str) -> Result<(), PersistenceError>;
    fn mark_obligation_delivered(&self, obligation_id: &str) -> Result<(), PersistenceError>;
    fn mark_obligation_failed(
        &self,
        obligation_id: &str,
        error: &str,
    ) -> Result<(), PersistenceError>;
    fn mark_obligation_abandoned(
        &self,
        obligation_id: &str,
        error: &str,
    ) -> Result<(), PersistenceError>;
    fn release_runtime_obligation_claim(
        &self,
        obligation_id: &str,
        error: &str,
        owner: &OwnerStamp,
    ) -> Result<bool, PersistenceError>;
    fn sweep_recoverable_obligations(
        &self,
        now: Option<f64>,
        deliverable_platforms: Option<&HashSet<String>>,
        deliverable_targets: Option<&HashSet<(String, String)>>,
        owner: &OwnerStamp,
        dead_owners: &HashSet<RecordedOwner>,
    ) -> Result<Vec<ClaimedObligation>, PersistenceError>;
    fn sweep_failed_obligations_for_runtime(
        &self,
        platform: &str,
        now: Option<f64>,
        profile: Option<&str>,
        owner: &OwnerStamp,
        due: &[RetryDue],
    ) -> Result<Vec<ClaimedObligation>, PersistenceError>;
    fn get_compression_lock_holder(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<String>, PersistenceError>;
    fn turn_lease_expires_at(
        &self,
        session_id: &SessionId,
        holder: &str,
    ) -> Result<Option<f64>, PersistenceError>;
    fn list_active_turn_lease_ids(&self) -> Result<Vec<SessionId>, PersistenceError>;
    fn list_unexpired_turn_lease_holders(
        &self,
        now: f64,
    ) -> Result<Option<Vec<String>>, PersistenceError>;
    fn list_active_delegation_owners(&self)
        -> Result<Option<Vec<RecordedOwner>>, PersistenceError>;
    fn get_handoff(&self, session_id: &SessionId)
        -> Result<Option<HandoffState>, PersistenceError>;
    fn list_pending_handoffs(&self) -> Result<Vec<PendingHandoff>, PersistenceError>;
    fn has_pending_handoffs(&self) -> Result<bool, PersistenceError>;
    fn get_delegation(
        &self,
        delegation_id: &DelegationId,
    ) -> Result<Option<DelegationRecord>, PersistenceError>;
    fn list_finished_delegations(
        &self,
        origin_ui_session_id: &str,
        parent_session_id: &str,
        limit: i64,
        now: Option<f64>,
        parent_session_ids: &[String],
    ) -> Result<Vec<FinishedDelegationRow>, PersistenceError>;
    fn list_owned_failed_obligations(
        &self,
        owner: &OwnerStamp,
    ) -> Result<Vec<FailedObligationRow>, PersistenceError>;
    fn list_inflight_delegations(&self) -> Result<Vec<InflightDelegation>, PersistenceError>;
    fn has_replayable_completions(&self) -> Result<bool, PersistenceError>;
    fn list_orphan_completion_owners(
        &self,
        now: f64,
    ) -> Result<HashSet<RecordedOwner>, PersistenceError>;
    fn list_orphan_completions(&self, now: f64) -> Result<Vec<OrphanCompletion>, PersistenceError>;
    fn list_orphan_completion_offers(
        &self,
        now: f64,
        exclude_ids: &HashSet<DelegationId>,
        dead_owners: &HashSet<RecordedOwner>,
        lost_ids: &HashSet<DelegationId>,
    ) -> Result<Vec<PendingCompletion>, PersistenceError>;
    fn get_admitted_completion(
        &self,
        delegation_id: &DelegationId,
    ) -> Result<Option<PendingCompletion>, PersistenceError>;
    fn list_obligation_owners(&self) -> Result<HashSet<RecordedOwner>, PersistenceError>;
    fn list_runtime_retry_candidates(
        &self,
        platform: &str,
        profile: Option<&str>,
        owner: &OwnerStamp,
    ) -> Result<Vec<RetryCandidate>, PersistenceError>;
    fn list_pending_obligation_sessions(&self) -> Result<HashSet<String>, PersistenceError>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct DelegationRecord(DelegationRecordInput);
impl std::ops::Deref for DelegationRecord {
    type Target = DelegationRecordInput;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl DelegationRecord {
    pub fn new(row: DelegationRecordInput) -> Result<Self, &'static str> {
        if row.delegation_id.0.is_empty() {
            return Err("DelegationRecord.delegation_id must be non-empty");
        }
        if row.delivery_attempts < 0 {
            return Err("DelegationRecord.delivery_attempts must be >= 0");
        }
        Ok(Self(row))
    }
}

pub fn turn_lease_holder_pid(holder: &str) -> Option<i64> {
    holder
        .split(':')
        .filter_map(|s| s.strip_prefix("pid="))
        .find(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?
        .parse()
        .ok()
        .filter(|n| *n > 0)
}

fn raw_flood_wait(text: &str) -> Option<f64> {
    for line in text.split('\n') {
        let Some((_, tail)) = line.split_once("flood control exceeded") else {
            continue;
        };
        for (at, phrase) in tail.match_indices("retry in") {
            let rest = &tail[at + phrase.len()..];
            let digits = rest.trim_start();
            if digits.len() == rest.len() {
                continue;
            }
            let whole = digits.bytes().take_while(u8::is_ascii_digit).count();
            if whole == 0 {
                continue;
            }
            let fraction = digits[whole..]
                .strip_prefix('.')
                .map_or(0, |s| s.bytes().take_while(u8::is_ascii_digit).count());
            let end = if fraction > 0 {
                whole + 1 + fraction
            } else {
                whole
            };
            if let Ok(value) = digits[..end].parse() {
                return Some(value);
            }
        }
    }
    None
}

pub fn is_flood_error(error: &str) -> bool {
    let text = error.trim().to_lowercase();
    text.starts_with("flood_control:") || raw_flood_wait(&text).is_some()
}

pub fn flood_not_before(updated_at: impl ToString, last_error: &str) -> f64 {
    let timestamp = updated_at.to_string().trim().parse::<f64>().unwrap_or(0.0);
    let text = last_error.trim().to_lowercase();
    let wait = if let Some(seconds) = text.strip_prefix("flood_control:") {
        seconds.trim().parse::<f64>().ok()
    } else {
        raw_flood_wait(&text)
    };
    timestamp + wait.filter(|s| *s > 0.0).unwrap_or(60.0)
}

fn strip_promises(payload: &mut JsonValue) {
    if let Some(obj) = payload.as_object_mut() {
        for key in [
            "auto_resume",
            "auto_gave_up",
            "waiting_to_resume",
            "resumable_subagent_ids",
        ] {
            obj.remove(key);
        }
        if let Some(children) = obj.get_mut("results").and_then(JsonValue::as_array_mut) {
            children.iter_mut().for_each(strip_promises);
        }
    }
}

/// Once cancellation is durable, remove nested retry promises and ensure the
/// event reflects the settled child outcomes.
pub fn cancelled_delegation_payload(
    event: &JsonValue,
    result: &JsonValue,
    cancelled_error: Option<&str>,
) -> (JsonValue, JsonValue) {
    let (mut event, mut result) = (event.clone(), result.clone());
    for payload in [&mut event, &mut result] {
        strip_promises(payload);
        if let (Some(error), Some(obj)) = (cancelled_error, payload.as_object_mut()) {
            obj.insert("error".into(), error.into());
        }
    }
    if let (Some(slot), Some(children)) = (event.get_mut("results"), result.get("results")) {
        slot.clone_from(children);
    }
    (event, result)
}

pub struct LeaseWait<'a> {
    pub ttl_seconds: f64,
    pub wait_seconds: f64,
    pub poll_interval_seconds: f64,
    pub wait_notice_interval_seconds: f64,
    pub acquire_patience_s: f64,
    pub on_wait: Option<&'a dyn Fn(f64)>,
    pub on_contended: Option<&'a dyn Fn()>,
    pub should_abort: Option<&'a dyn Fn() -> bool>,
}

impl Default for LeaseWait<'_> {
    fn default() -> Self {
        Self {
            ttl_seconds: 300.0,
            wait_seconds: 1800.0,
            poll_interval_seconds: 1.0,
            wait_notice_interval_seconds: 15.0,
            acquire_patience_s: 0.5,
            on_wait: None,
            on_contended: None,
            should_abort: None,
        }
    }
}

fn notify<T: Default>(callback: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback)).unwrap_or_else(|_| {
        eprintln!("turn lease wait callback failed");
        T::default()
    })
}

/// The caller's transaction ends after every attempt. Only contention is
/// retried as an error. An occupied lease is reported separately.
pub fn acquire_turn_lease_waiting(
    coordination: &dyn CoordinationRepository,
    session_id: &SessionId,
    holder: &str,
    options: &LeaseWait<'_>,
) -> Result<bool, PersistenceError> {
    let start = std::time::Instant::now();
    wait_for_lease(
        options,
        |patience| {
            coordination.try_acquire_turn_lease(
                session_id,
                holder,
                options.ttl_seconds,
                Some(patience),
            )
        },
        || start.elapsed().as_secs_f64(),
        |seconds| std::thread::sleep(std::time::Duration::from_secs_f64(seconds)),
        || {
            use std::hash::{BuildHasher, RandomState};
            let sample = RandomState::new().hash_one(holder);
            0.02 + 0.13 * (sample as f64 / u64::MAX as f64)
        },
    )
}

pub fn wait_for_lease(
    options: &LeaseWait<'_>,
    mut attempt: impl FnMut(f64) -> Result<bool, PersistenceError>,
    clock: impl Fn() -> f64,
    mut sleep: impl FnMut(f64),
    mut jitter: impl FnMut() -> f64,
) -> Result<bool, PersistenceError> {
    let deadline = clock() + options.wait_seconds.max(0.0);
    let base = options.acquire_patience_s;
    let mut patience = base;
    let mut started = None;
    let mut last_notice = None;
    let interval = options.wait_notice_interval_seconds.max(0.0);
    loop {
        if options.should_abort.is_some_and(notify) {
            return Ok(false);
        }
        match attempt(patience) {
            Ok(true) => return Ok(true),
            Err(PersistenceError::StoreContention { .. }) => {
                if let Some(callback) = options.on_contended {
                    notify(callback);
                }
                patience = (base + options.poll_interval_seconds.max(0.0))
                    .min((deadline - clock()).max(base));
                let remaining = deadline - clock();
                if remaining <= 0.0 {
                    return Ok(false);
                }
                sleep(jitter().min(remaining.max(0.001)));
                continue;
            }
            Err(e) => return Err(e),
            Ok(false) => patience = base,
        }
        let now = clock();
        let remaining = deadline - now;
        if remaining <= 0.0 {
            return Ok(false);
        }
        let elapsed = (now - *started.get_or_insert(now)).max(0.0);
        if let Some(callback) = options.on_wait {
            if interval == 0.0 || last_notice.is_none_or(|last| now - last >= interval) {
                notify(|| callback(elapsed));
                last_notice = Some(now);
            }
        }
        sleep(options.poll_interval_seconds.max(0.01).min(remaining));
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PendingHandoff {
        session_id [one SessionId],
        platform,
        title,
        started_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    OwnerStamp {
        pid,
        started_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RecordedOwner {
        pid,
        started_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PendingCompletion {
        delegation_id [one DelegationId],
        event,
        completed_at,
        dispatched_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    InflightDelegation {
        delegation_id [one DelegationId],
        origin_session,
        origin_ui_session_id,
        parent_session_id [optional SessionId],
        dispatched_at,
        owner_pid,
        owner_started_at,
        task,
        origin_session_id,
        result,
        state,
        updated_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    FinishedDelegationRow {
        delegation_id [one DelegationId],
        state,
        dispatched_at,
        completed_at,
        task,
        result,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ClaimedObligation {
        obligation_id,
        session_key,
        platform,
        chat_id,
        thread_id,
        content,
        profile,
        attempts,
        needs_marker => false,
        marker => null,
        runtime_recovery => false,
        last_error => null,
        adopted => false,
        not_before => null,
        routing_metadata => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    FailedObligationRow {
        platform,
        adapter_profile,
        updated_at,
        last_error,
        attempts,
        created_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RetryCandidate {
        obligation_id,
        updated_at,
        last_error,
        attempts,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    RetryDue {
        obligation_id,
        updated_at,
        last_error,
        attempts,
        not_before,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    #[test]
    fn flood_resend_uses_reported_wait_or_fallback() {
        let raw = "Flood control exceeded. Retry in 12.5 seconds";
        assert!(is_flood_error(raw));
        assert_eq!(flood_not_before(10, raw), 22.5);
        assert_eq!(flood_not_before("unknown", "flood_control:-1"), 60.0);
        assert_eq!(flood_not_before(1, " FLOOD_CONTROL:7 "), 8.0);
        assert!(!is_flood_error("retry in 2"));
        assert_eq!(turn_lease_holder_pid("x:pid=12:turn=y"), Some(12));
        assert_eq!(turn_lease_holder_pid("xpid=1:pid=0"), None);
    }
    #[test]
    fn cancellation_clears_nested_promises_and_keeps_actual_outcomes() {
        let event = json!({"results":[1],"auto_gave_up":true});
        let result = json!({"results":[{"results":[{"auto_resume":true,"answer":42}],"waiting_to_resume":true}],"resumable_subagent_ids":["a"]});
        let (e, r) = cancelled_delegation_payload(&event, &result, Some("stop"));
        assert_eq!(
            r,
            json!({"error":"stop","results":[{"results":[{"answer":42}]}]})
        );
        assert_eq!(e, r);
        assert!(event.get("auto_gave_up").is_some());
        assert!("dropped".parse::<CompletionDelivery>().is_err());
    }
    #[test]
    fn contention_increases_patience_without_wait_notice() {
        let now = Cell::new(0.0);
        let waits = RefCell::new(Vec::new());
        let contended = Cell::new(false);
        let mut attempts = Vec::new();
        let notice = |n| waits.borrow_mut().push(n);
        let contention = || contended.set(true);
        let options = LeaseWait {
            on_wait: Some(&notice),
            on_contended: Some(&contention),
            ..Default::default()
        };
        let acquired = wait_for_lease(
            &options,
            |p| {
                attempts.push(p);
                match attempts.len() {
                    1 => Err(PersistenceError::contention("busy")),
                    4 => Ok(true),
                    _ => Ok(false),
                }
            },
            || now.get(),
            |n| now.set(now.get() + n),
            || 0.05,
        )
        .unwrap();
        assert!(acquired && contended.get());
        assert_eq!(attempts, [0.5, 1.5, 0.5, 0.5]);
        assert_eq!(*waits.borrow(), [0.0]);
    }
    #[test]
    fn lease_respects_abort_timeout_and_non_contention_errors() {
        let mut options = LeaseWait {
            should_abort: Some(&|| true),
            ..Default::default()
        };
        assert!(!wait_for_lease(&options, |_| panic!(), || 0.0, |_| panic!(), || 0.1).unwrap());
        options.should_abort = None;
        options.wait_seconds = 0.2;
        let now = Cell::new(0.0);
        assert!(!wait_for_lease(
            &options,
            |_| Ok(false),
            || now.get(),
            |n| now.set(now.get() + n),
            || 0.1
        )
        .unwrap());
        assert_eq!(now.get(), 0.2);
        assert!(wait_for_lease(
            &options,
            |_| Err(PersistenceError::StoreUnavailable("offline".into())),
            || 0.0,
            |_| panic!(),
            || 0.1
        )
        .is_err());
    }
}
