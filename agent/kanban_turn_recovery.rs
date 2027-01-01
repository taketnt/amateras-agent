use serde_json::Value;
pub const DEFAULT_MAX_RECOVERY_ATTEMPTS: usize = 3;
pub fn recovery_delay_seconds(attempt: usize) -> u64 {
    [15, 45, 90][attempt.saturating_sub(1).min(2)]
}
/// Call only after checking the live worker claim. This never schedules a retry.
pub fn should_recover_turn(result: &Value, attempt: usize, max: usize, live_claim: bool) -> bool {
    live_claim
        && attempt < max
        && result["interrupted"] != true
        && result["failed"] == true
        && result["failure_retryable"] == true
        && !result["turn_exit_reason"]
            .as_str()
            .is_some_and(|s| s.starts_with("max_iterations_reached"))
        && !matches!(
            result["failure_reason"].as_str(),
            Some("rate_limit" | "billing" | "upstream_rate_limit")
        )
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_CLAIM_LOCK", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_DB", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_RUN_ID", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TURN_RECOVERY", InputType::Text, None),
    ]
};

pub fn matches_off_values(value: &str) -> bool {
    matches!(value, "0" | "false" | "no" | "off")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        failed,
        failure_reason || "",
        failure_retryable,
        final_response || "",
        interrupted,
        turn_exit_reason || "",
    }
}

crate::native::inputs::required! {
    Row {
        claim_expires,
        claim_lock,
        current_run_id,
        status,
        worker_pid,
    }
    Run {
        claim_expires,
        ended_at,
        worker_pid,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        error_or_final_response ["error", "final_response"],
    }
}

crate::native::inputs::checks! {
    Result {
        failed_is_not_true ["failed"] ne => true,
        failure_retryable_is_not_true ["failure_retryable"] ne => true,
        interrupted_is_true ["interrupted"] eq => true,
    }
}
