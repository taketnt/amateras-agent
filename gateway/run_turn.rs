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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HygieneFailure {
    IdleTimeout,
    TotalCeiling,
    CommitCancelled,
    HoldExpired,
    SummaryAborted,
}
impl HygieneFailure {
    /// Fixed diagnostics only. Provider errors may contain messages or credentials.
    pub fn reason(self) -> &'static str {
        match self {
            Self::IdleTimeout => {
                "session hygiene compression timed out with no output from the summary model"
            }
            Self::TotalCeiling => "session hygiene compression total ceiling exhausted",
            Self::CommitCancelled => "session hygiene compression cancelled at commit fence",
            Self::HoldExpired => "hygiene compression deferred: turn-hold budget expired",
            Self::SummaryAborted => "session hygiene compression aborted",
        }
    }
}

crate::native::inputs::fields! {
    Msg {
        content,
        role,
    }
    Response {
        failed,
        final_response || "",
        response_previewed,
        response_transformed,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    AgentResult {
        notification_reply_muted ["_notification_reply_muted"],
        queued_terminal_inbound_id,
    }
    Result {
        interrupt_message,
        interrupted,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    DeliveryResult {
        failed,
        final_response => "",
        response_previewed,
    }
    UserConfig {
        agent || {},
        platform_toolsets || {},
    }
}

crate::native::inputs::required! {
    AgentResult {
        queued_terminal_notification_category,
        queued_terminal_reply_private,
    }
    Response {
        already_sent,
        final_response,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    AgentResult {
        queued_terminal_notification_category ["queued_terminal_notification_category"],
        queued_terminal_reply_private ["queued_terminal_reply_private"],
    }
    Captured {
        result ["result"],
    }
    Merged {
        queued_terminal_inbound_id ["queued_terminal_inbound_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agg {
        model,
        provider,
    }
}

crate::native::inputs::assign! {
    Captured {
        set_result ["result"],
    }
    Response {
        set_notification_reply_muted ["_notification_reply_muted"],
    }
    Result {
        set_already_sent ["already_sent"] => true,
        set_media_already_delivered ["media_already_delivered"],
    }
}

crate::native::inputs::checks! {
    Response {
        has_response_previewed ["response_previewed"] truthy,
        has_response_transformed ["response_transformed"] truthy,
    }
    Result {
        has_interrupt_message ["interrupt_message"] truthy,
        has_interrupted ["interrupted"] truthy,
    }
}
