//! Determine whether the agent or the gateway owns transcript persistence.
use crate::agent::persisted_turn_receipt::TurnReceipt;
use serde_json::Value;
use std::collections::HashSet;
pub fn agent_persisted_flag(
    result: &Value,
    started_with_db: bool,
    user_index: Option<usize>,
) -> bool {
    if let Some(explicit) = result["agent_persisted"].as_bool() {
        return explicit;
    }
    if !started_with_db {
        return false;
    }
    if result["failure_reason"]
        .as_str()
        .is_some_and(|v| v.starts_with("session_persistence_failed:"))
    {
        return user_index
            .and_then(|idx| result["messages"].get(idx))
            .is_some_and(|m| m["_db_persisted"] == true);
    }
    true
}
pub fn persisted_turn(
    result: &Value,
    history: &[Value],
    start: i64,
    compressions: Option<u64>,
    current: Option<u64>,
    uids: &HashSet<String>,
    same_row: impl Fn(&Value, &Value) -> bool,
) -> Option<Value> {
    let status = if result["interrupted"] == true {
        "interrupted"
    } else if result["failed"] == true
        || result["error"].as_str().is_some_and(|s| !s.is_empty())
        || result["error"].is_object()
    {
        "error"
    } else {
        "complete"
    };
    TurnReceipt {
        history,
        start,
        raw: &result["final_response"],
        status,
        compression_unchanged: compressions.is_some() && compressions == current,
        turn_uids: uids,
    }
    .persisted_turn_receipt(result["messages"].as_array()?, same_row)
}
pub fn settled_result<T, E>(outcome: &str, ready: impl FnOnce() -> Result<T, E>) -> Option<T> {
    if outcome == "ambiguous" {
        None
    } else {
        ready().ok()
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_SESSION_KEY", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Settings {
        confirmed_runtime_lock,
        route_source,
        route,
        requested_runtime,
    }
    ModelCfg {
        provider,
        default,
    }
}

pub const ORDERED_LEDGER_PASSTHROUGH_KEYS: &[&str] = &[
    "estimated_cost_usd",
    "cost_status",
    "cost_source",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "total_tokens",
    "provider",
    "turn_exit_reason",
    "service_tier",
];

pub const ORDERED_FAILURE_DESCRIPTOR_KEYS: &[&str] = &[
    "auth_kind",
    "free_tier",
    "free_plan_limit",
    "failure_retryable",
    "failure_resets_at",
    "usage_window_message",
    "primary_auth_failure",
    "tools_may_have_run",
];

crate::native::inputs::fields! {
    RuntimeKwargs {
        provider,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        agent_persisted,
        api_calls => 0,
        completed,
        compression_deferred => false,
        compression_exhausted => false,
        error,
        final_response,
        interrupt_message,
        last_reasoning,
        partial => false,
        provider || "",
        response_reused => false,
        turn_exit_reason,
        unsaved,
        usage_limit,
        warning,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ApprovalData {
        command => "",
        description,
        request_id,
        why || "",
    }
    ModelCfg {
        default_field ["default"] || "",
        provider || "",
    }
    Settings {
        route_source || "",
    }
    TurnRoute {
        request_overrides || {},
        service_tier,
    }
}

crate::native::inputs::required! {
    Api {
        adapter,
        content,
        history,
        relay_metadata,
        settings,
    }
    Captured {
        usage,
    }
    Entry {
        choices,
        multi_select,
        qid,
        question,
    }
    First {
        text,
    }
    Flags {
        smart_denied,
    }
    Result {
        error,
        final_response,
        unsaved,
        warning,
    }
    TurnRoute {
        model,
        runtime,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        failed_or_error ["failed", "error"],
    }
    Settings {
        route_or_requested_runtime ["route", "requested_runtime"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Api {
        content,
        relay_metadata,
        resolved_runtime,
        resume_unanswered,
    }
    First {
        text => "",
        type_field ["type"],
    }
    Frozen {
        model,
    }
    Result {
        failed,
        interrupted,
    }
    Settings {
        confirmed_runtime_lock,
        requested_runtime,
        route,
    }
}

crate::native::inputs::edits! {
    Result {
        setdefault_agent_persisted insert ["agent_persisted"] => false,
    }
}

crate::native::inputs::assign! {
    CancelledFlag {
        set_cancelled ["cancelled"] => true,
    }
    Captured {
        set_result ["result"],
        set_usage ["usage"],
    }
    Kwargs {
        set_hold_silence_reply ["hold_silence_reply"] => true,
        set_persist_user_display_kind ["persist_user_display_kind"],
        set_persist_user_display_metadata ["persist_user_display_metadata"],
        set_persist_user_message ["persist_user_message"],
        set_persist_user_message_uid ["persist_user_message_uid"],
        set_persist_user_platform_id ["persist_user_platform_id"],
        set_persist_user_timestamp ["persist_user_timestamp"],
        set_prelude ["prelude"],
        set_relay_metadata ["relay_metadata"],
        set_title_user_message ["title_user_message"],
    }
    Reply {
        set_outcome ["outcome"] => "cancelled",
    }
    Result {
        set_failure_reason ["failure_reason"],
        set_failure_retryable ["failure_retryable"] => false,
        set_final_response ["final_response"],
    }
}

crate::native::inputs::checks! {
    Api {
        has_resume_unanswered ["resume_unanswered"] truthy,
    }
    First {
        type_is_text ["type"] eq => "text",
    }
    Result {
        completed_is_not_false ["completed"] ne => false,
    }
    Settings {
        has_confirmed_runtime_lock ["confirmed_runtime_lock"] truthy,
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        default_field_strip ["default"] trim false true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Result {
        provider_strip_lower ["provider"] trim_lower false true => "",
    }
}
