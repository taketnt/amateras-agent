//! Delivery state for local completion events. No timers or network dispatch.
use super::registry::{Action, Approval, Check, Key, Registry, State};
use serde_json::Value;
pub const DEFAULT_MAX_ASYNC_CHILDREN: usize = 3;
pub const MAX_RETAINED_COMPLETED: usize = 50;
pub const STALL_GRACE_SECONDS: u64 = 120;
pub fn batch_status(combined: &Value) -> &'static str {
    if combined["results"]
        .as_array()
        .is_some_and(|a| !a.is_empty() && a.iter().all(|r| r["status"] != "completed"))
    {
        "error"
    } else {
        "completed"
    }
}
#[derive(PartialEq, Eq, Debug)]
pub struct Claim {
    key: Key,
    attempt: u32,
    expires: u64,
}
pub struct Completion {
    key: Key,
    payload: Value,
    created: u64,
    until: u64,
    lease_end: Option<u64>,
    attempts: u32,
    max_attempts: u32,
    delivered: bool,
}
impl Completion {
    pub fn new(
        registry: &Registry,
        key: &Key,
        payload: Value,
        now: u64,
        max_age: u64,
        max_attempts: u32,
    ) -> Check<Self> {
        let row = registry.lookup(key)?;
        if row.state.active() || max_attempts == 0 || max_age == 0 || !payload.is_object() {
            return Err("invalid completion");
        }
        Ok(Self {
            key: key.clone(),
            payload,
            created: now,
            until: now.saturating_add(max_age),
            lease_end: None,
            attempts: 0,
            max_attempts,
            delivered: false,
        })
    }
    pub fn claim(
        &mut self,
        registry: &Registry,
        now: u64,
        ttl: u64,
        gate: &mut impl Approval,
    ) -> Check<Claim> {
        let row = registry.lookup(&self.key)?;
        if row.state.active()
            || self.delivered
            || now < self.created
            || now >= self.until
            || self.attempts >= self.max_attempts
            || ttl == 0
            || self.lease_end.is_some_and(|end| now < end)
        {
            return Err("completion not claimable");
        }
        gate.approve(&self.key, Action::ClaimDelivery)?;
        self.attempts += 1;
        let expires = now.saturating_add(ttl).min(self.until);
        self.lease_end = Some(expires);
        Ok(Claim {
            key: self.key.clone(),
            attempt: self.attempts,
            expires,
        })
    }
    pub fn payload(&self, registry: &Registry, claim: &Claim, now: u64) -> Check<&Value> {
        registry.lookup(&self.key)?;
        if self.key != claim.key
            || self.lease_end != Some(claim.expires)
            || self.attempts != claim.attempt
            || now >= claim.expires
            || now < self.created
            || self.delivered
        {
            return Err("stale delivery claim");
        }
        Ok(&self.payload)
    }
    pub fn release(&mut self, registry: &Registry, claim: &Claim, now: u64) -> Check<()> {
        self.payload(registry, claim, now)?;
        self.lease_end = None;
        Ok(())
    }
    pub fn complete(
        &mut self,
        registry: &Registry,
        claim: &Claim,
        now: u64,
        gate: &mut impl Approval,
    ) -> Check<()> {
        self.payload(registry, claim, now)?;
        gate.approve(&self.key, Action::CompleteDelivery)?;
        self.lease_end = None;
        self.delivered = true;
        Ok(())
    }
    pub fn delivered(&self) -> bool {
        self.delivered
    }
}
#[derive(Default)]
pub struct StallMonitor {
    since: Option<u64>,
}
impl StallMonitor {
    pub fn stalled(&mut self, state: State, stale: bool, now: u64) -> bool {
        if state != State::Running || !stale {
            self.since = None;
            return false;
        }
        now.saturating_sub(*self.since.get_or_insert(now)) >= STALL_GRACE_SECONDS
    }
}

pub const ORDERED_ROUTING_KEYS: &[&str] = &["scope_id", "user_id", "user_name", "private_to"];

pub const ORDERED_ACTIVE_STATES: &[&str] = &["running", "stalling"];

pub const ORDERED_LIVE_STATES: &[&str] = &["running", "stalling", "finalizing"];

pub const ORDERED_FENCED_FIELDS: &[&str] = &["session_key", "parent_session_id"];

pub const ORDERED_STALL_META_KEYS: &[&str] = &[
    "stalled_after_quiet_seconds",
    "stall_threshold_seconds",
    "stall_phase",
    "stall_grace_seconds",
];

crate::native::inputs::fields! {
    Event {
        status => "completed",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        error,
        status,
        task_index,
    }
    Item {
        delegation_id,
    }
    Record {
        approval_lease ["_approval_lease"],
        completed_at,
        context,
        delegation_id,
        dispatched_at,
        finished_children ["_finished_children"] || {},
        goal => "",
        interrupted_at ["_interrupted_at"],
        is_batch,
        model,
        never_started ["_never_started"],
        origin_session_id => "",
        origin_ui_session_id => "",
        parent_session_id,
        progress_fn,
        progress_ts ["_progress_ts"],
        registration_id ["_registration_id"],
        role,
        stall_stopped ["_stall_stopped"],
        started ["_started"],
        status,
        task_index,
        task_indexes,
        toolsets,
    }
    Result {
        api_calls,
        error,
        exit_reason,
        group,
        live_transcripts,
        model,
        results,
        summary,
        total_duration_seconds,
    }
    Snapshot {
        approval_lease ["_approval_lease"],
        context,
        dispatched_at,
        goal => "",
        goals,
        model,
        origin_session_id => "",
        origin_ui_session_id => "",
        parent_session_id,
        role,
        toolsets,
    }
    Task {
        context,
        hide_transcript_paths,
        inline,
        is_batch,
        model,
        owner_cwd,
        role,
        task_indexes,
        task_transcripts || {},
        toolsets,
    }
}

pub const ORPHAN_SWEEP_INTERVAL_S: f64 = 30.0;
pub const NOTHING_OWED_MAX_AGE_S: f64 = 600.0;
pub const STALE_CHECK_INTERVAL: f64 = 30.0;
pub const STALE_IDLE_SECONDS: f64 = 450.0;
pub const STALE_IN_TOOL_SECONDS: f64 = 1200.0;
pub const OUTCOME_ROW_LIMIT: usize = 512;

crate::native::inputs::fields! {
    @module runtime_inputs;
    EventRecord {
        completed_at,
        dispatched_at,
        is_batch,
        stall_in_tool ["_stall_in_tool"],
        stall_quiet_seconds ["_stall_quiet_seconds"],
        stall_threshold_seconds ["_stall_threshold_seconds"],
    }
    Evt {
        delegation_id || "",
        task_failure_notice,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Diagnostics {
        task_transcripts,
    }
    Entry {
        task_index,
    }
    Event {
        error,
    }
    Handle {
        status,
    }
    Item {
        delegation_id,
    }
    Kwargs {
        delegation_id,
    }
    Record {
        delegation_id,
        dispatched_at,
        goals,
        progress_fn,
        session_key,
        slot_key,
    }
    Result {
        api_calls,
        group,
        results,
    }
    Saved {
        result,
    }
    Task {
        goals,
    }
    Unit {
        task_indexes,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Result {
        stall_grace_seconds ["stall_grace_seconds"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Task {
        task_indexes_or_goals ["task_indexes", "goals"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Combined {
        results || [],
    }
    Partial {
        partial,
        results,
    }
    Record {
        goals || [],
    }
    Saved {
        result,
    }
    Task {
        goal || "",
    }
}

crate::native::inputs::edits! {
    Record {
        setdefault_finished_children insert ["_finished_children"] => {},
    }
}

crate::native::inputs::assign! {
    Diagnostics {
        set_git_state_hint ["git_state_hint"],
        set_hide_transcript_paths ["hide_transcript_paths"] => true,
        set_resumable_subagent_ids ["resumable_subagent_ids"],
        set_transcript_tails ["transcript_tails"],
    }
    Entry {
        set_auto_resume ["auto_resume"],
        set_seconds_since_activity ["seconds_since_activity"],
        set_task_index ["task_index"],
    }
    Event {
        set_results ["results"],
    }
    Evt {
        set_restored ["restored"] => true,
        set_startup_replay ["startup_replay"] => true,
    }
    Item {
        set_children_activity ["children_activity"],
        set_in_tool ["in_tool"],
        set_profile_home ["profile_home"],
        set_seconds_since_progress ["seconds_since_progress"],
    }
    Record {
        set_approval_lease ["_approval_lease"],
        set_completed_at ["completed_at"],
        set_interrupt_fn ["interrupt_fn"] => null,
        set_progress_fn ["progress_fn"] => null,
        set_stall_stopped ["_stall_stopped"],
        set_status ["status"] => "finalizing",
    }
    Task {
        set_owner_cwd ["owner_cwd"],
        set_registration_id ["registration_id"],
    }
}

crate::native::inputs::checks! {
    EventRecord {
        has_is_batch ["is_batch"] truthy,
    }
    Evt {
        has_task_failure_notice ["task_failure_notice"] truthy,
        type_is_async_delegation ["type"] eq => "async_delegation",
        type_is_not_async_delegation ["type"] ne => "async_delegation",
    }
    Record {
        has_is_batch ["is_batch"] truthy,
        has_stall_stopped ["_stall_stopped"] truthy,
        has_started ["_started"] truthy,
        status_is_stalling ["status"] eq => "stalling",
    }
    Result {
        has_results ["results"] truthy,
    }
    Saved {
        result_is_not_null ["result"] ne => null,
    }
    Task {
        has_hide_transcript_paths ["hide_transcript_paths"] truthy,
        has_inline ["inline"] truthy,
        has_is_batch ["is_batch"] truthy,
    }
}
