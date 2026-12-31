//! Preserve setup rows and start the bounded tail at a user boundary.
use serde_json::Value;
pub fn bound_model_input_without_hygiene(history: &[Value], limit: usize) -> Vec<Value> {
    if limit == 0 {
        return vec![];
    }
    if history.len() <= limit {
        return history.to_vec();
    }
    let head = history
        .iter()
        .take_while(|r| matches!(r["role"].as_str(), Some("system" | "session_meta")))
        .count()
        .min(limit - 1);
    let mut tail = history.len() - (limit - head);
    while tail < history.len() && history[tail].is_object() && history[tail]["role"] != "user" {
        tail += 1
    }
    [&history[..head], &history[tail..]].concat()
}
pub fn hygiene_no_commit_reason(agent: &Value) -> String {
    if agent["_last_compression_attempt_recorded"] != true {
        return "compression did not run".into();
    }
    let skip = &agent["_compression_skipped_due_to_lock"];
    if skip == true || skip.is_string() {
        return "attempt skipped: compression lease held by another process".into();
    }
    if let Some(block) = agent["_compression_blocked_transient"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        return format!("attempt blocked: {block}");
    }
    if agent["_last_compression_attempt_in_place"].is_null() {
        let reason = if agent["_last_compression_timed_out"] == true {
            "summary timed out"
        } else {
            "aborted before commit"
        };
        let warning = agent["_last_compression_summary_warning"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| format!(": {s}"))
            .unwrap_or_default();
        return format!("attempt {reason}{warning}");
    }
    if agent["_session_db"].is_null() {
        "no session_db on the hygiene agent".into()
    } else {
        "in-place commit did not complete".into()
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("GATEWAY_PROXY_URL", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    UserConfig {
        platform_toolsets,
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
    }
}
