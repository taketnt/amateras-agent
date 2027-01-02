pub const PASSTHROUGH_PARAMS: &[&str] = &[
    "model",
    "max_iterations",
    "save_trajectories",
    "verbose_logging",
    "quiet_mode",
    "tool_progress_mode",
    "ephemeral_system_prompt",
    "platform",
    "skip_context_files",
    "load_soul_identity",
    "pass_session_id",
    "log_prefix_chars",
    "providers_allowed",
    "providers_ignored",
    "providers_order",
    "provider_sort",
    "provider_require_parameters",
    "provider_data_collection",
    "openrouter_min_coding_score",
    "enabled_toolsets",
    "disabled_toolsets",
    "max_tokens",
    "reasoning_config",
    "service_tier",
    "side_agent",
    "memory_agent_context",
];
pub const GATEWAY_IDENTITY_PARAMS: &[&str] = &[
    "user_id",
    "user_id_alt",
    "user_name",
    "chat_id",
    "chat_name",
    "chat_type",
    "thread_id",
    "gateway_session_key",
];
pub const CALLBACK_PARAMS: &[&str] = &[
    "tool_progress_callback",
    "tool_start_callback",
    "tool_complete_callback",
    "tool_result_metadata_callback",
    "thinking_callback",
    "reasoning_callback",
    "clarify_callback",
    "read_terminal_callback",
    "read_preview_callback",
    "drive_preview_callback",
    "read_window_below_callback",
    "connection_callback",
    "tour_callback",
    "theme_callback",
    "setup_beat_callback",
    "step_callback",
    "stream_delta_callback",
    "interim_assistant_callback",
    "status_callback",
    "notice_callback",
    "notice_clear_callback",
    "event_callback",
    "reaction_callback",
    "tool_gen_callback",
];
pub fn copy_init_params(input: &serde_json::Value) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for &name in PASSTHROUGH_PARAMS
        .iter()
        .chain(GATEWAY_IDENTITY_PARAMS)
        .chain(CALLBACK_PARAMS)
    {
        if let Some(value) = input.get(name) {
            let key = if GATEWAY_IDENTITY_PARAMS.contains(&name) {
                format!("_{name}")
            } else {
                name.to_owned()
            };
            out.insert(key, value.clone());
        }
    }
    serde_json::Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_groups_keep_upstream_order() {
        assert_eq!(
            (
                PASSTHROUGH_PARAMS.len(),
                GATEWAY_IDENTITY_PARAMS.len(),
                CALLBACK_PARAMS.len()
            ),
            (26, 8, 24)
        );
        assert_eq!(PASSTHROUGH_PARAMS[0], "model");
        assert_eq!(GATEWAY_IDENTITY_PARAMS[7], "gateway_session_key");
        assert_eq!(CALLBACK_PARAMS[23], "tool_gen_callback");
    }
}
