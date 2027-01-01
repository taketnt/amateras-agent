//! Scheduling verdicts only. Even a due candidate requires explicit approval.
use super::registry::{Action, Approval, Check, Key, Registry, State};
use serde_json::Value;
pub const MAX_AUTO_ATTEMPTS: u64 = 2;
pub const DEFAULT_DEADLINE_MINUTES: u64 = 360;
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Manual,
    Cancelled,
    Superseded,
    Expired,
    Exhausted,
    Waiting,
    NeedsApproval,
}
pub fn evaluate(
    record: &Value,
    now: f64,
    deadline_minutes: u64,
    owner: Option<(u64, u64)>,
) -> Verdict {
    if record["cancelled"] == true || record["state"] == "cancelled" {
        return Verdict::Cancelled;
    }
    if record["state"] == "superseded" {
        return Verdict::Superseded;
    }
    if record["state"] != "resumable"
        || !now.is_finite()
        || record["auto_promised"] != true
        || !matches!(&record["auto_off"], Value::Null | Value::Bool(false))
        || (record["pin_paths"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
            && record["pinned"] != true)
    {
        return Verdict::Manual;
    }
    if record["auto_attempts"].as_u64().unwrap_or(0) >= MAX_AUTO_ATTEMPTS {
        return Verdict::Exhausted;
    }
    let Some(first) = record["auto_first_stopped_at"]
        .as_f64()
        .or_else(|| record["stopped_at"].as_f64())
    else {
        return Verdict::Manual;
    };
    let deadline = first + deadline_minutes as f64 * 60.0;
    if first > now || first < 0.0 || !deadline.is_finite() {
        return Verdict::Manual;
    }
    if now > deadline {
        return Verdict::Expired;
    }
    match record["resume_mode"].as_str() {
        Some("AUTO_AT") => match record["next_attempt_at"].as_f64() {
            Some(at) if at > deadline => Verdict::Expired,
            Some(at) if at <= now => Verdict::NeedsApproval,
            Some(_) => Verdict::Waiting,
            None => Verdict::Manual,
        },
        Some("AUTO_ON_BOOT") => match (
            record["owner_pid"]
                .as_u64()
                .zip(record["owner_started_at"].as_u64()),
            owner,
        ) {
            (Some(a), Some(b)) if a != b => Verdict::NeedsApproval,
            (Some(_), Some(_)) => Verdict::Waiting,
            _ => Verdict::Manual,
        },
        _ => Verdict::Manual,
    }
}
pub fn approve_candidate(
    registry: &Registry,
    key: &Key,
    record: &Value,
    now: f64,
    owner: Option<(u64, u64)>,
    gate: &mut impl Approval,
) -> Check<()> {
    if registry.lookup(key)?.state != State::Resumable
        || record["subagent_id"] != key.id.as_str()
        || record["generation"] != key.generation
        || evaluate(record, now, DEFAULT_DEADLINE_MINUTES, owner) != Verdict::NeedsApproval
    {
        return Err("resume candidate unavailable");
    }
    gate.approve(key, Action::ResumeCandidate)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        auto_resume,
        unstarted_auto,
        waiting_to_resume,
    }
    Record {
        auto_attempts || 0,
        auto_claim,
        auto_first_stopped_at,
        auto_gave_up,
        auto_note,
        auto_off,
        auto_promised,
        endpoint,
        expired,
        next_attempt_at,
        outcome || "unknown",
        owner_pid,
        owner_started_at,
        owners,
        pin_paths,
        pinned,
        resume_mode,
        state,
        stop_cause,
        stopped_at,
        task_index,
        unit_id,
    }
    Row {
        auto_claim,
        dispatched_at,
        origin_session || "",
        origin_session_id || "",
        origin_ui_session_id || "",
        owner_pid,
        result || {},
        state,
        task || {},
    }
    Task {
        goal || "",
        goals || [],
        task_indexes,
        task_transcripts || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        summary,
    }
}

crate::native::inputs::required! {
    Auto {
        at,
        gives_up_at,
    }
    Claimed {
        auto_last_at,
    }
    Hit {
        note,
        subagent_id,
    }
    Me {
        owner_pid,
        owner_started_at,
    }
    Owner {
        owner_pid,
        owner_started_at,
    }
    Record {
        auto_off,
        expired,
        next_attempt_at,
        subagent_id,
        unit_id,
    }
    Row {
        updated_at,
    }
    Unit {
        parent_session_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Record {
        auto_first_stopped_at_or_stopped_at ["auto_first_stopped_at", "stopped_at"],
        failure_reason_or_outcome ["failure_reason", "outcome"],
        unit_id_or_auto_off ["unit_id", "auto_off"],
    }
    Row {
        auto_claim_or_owner_pid ["auto_claim", "owner_pid"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Auto {
        at,
        attempt || 1,
        gives_up_at,
    }
    Prior {
        results,
    }
    Unit {
        parent_session_id,
    }
}

crate::native::inputs::checks! {
    Record {
        has_auto_gave_up ["auto_gave_up"] truthy,
        has_auto_off ["auto_off"] truthy,
        has_auto_promised ["auto_promised"] truthy,
        has_expired ["expired"] truthy,
        has_pin_paths ["pin_paths"] truthy,
        has_pinned ["pinned"] truthy,
        has_unit_id ["unit_id"] truthy,
        stop_cause_is_gateway_shutdown ["stop_cause"] eq => "gateway_shutdown",
    }
    Row {
        state_is_not_claimed ["state"] ne => "claimed",
    }
}

crate::native::inputs::normalized! {
    Task {
        goal_strip ["goal"] trim true true => "",
    }
}
