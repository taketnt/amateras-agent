//! Build session-local state without opening clients or starting background work.
use super::{
    agent_init_fallback::fallback_entries,
    agent_init_ollama::configure_ollama_num_ctx,
    agent_init_params::copy_init_params,
    agent_init_session::publish_session_id,
    auxiliary_custom_credentials::valid_endpoint,
    auxiliary_openai_url::{loopback, parse_endpoint},
};
use serde_json::{json, Value};

pub fn normalize_run_budget_seconds(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
}

pub fn resolve_compression_threshold(
    global: f64,
    configured: Option<f64>,
    model: &str,
    codex_auto: bool,
) -> (f64, Option<Value>) {
    match configured {
        None => (global, None),
        Some(v) if !codex_auto => (v, None),
        Some(v) if v <= global + 1e-9 => (global, None),
        Some(v) => (v, Some(json!({"model":model,"from":global,"to":v}))),
    }
}

pub fn init_turn_state(state: &mut Value, budget: &Value, now: f64) {
    for k in [
        "_iteration_budget_warning_injected",
        "_budget_exhausted_injected",
        "_budget_grace_call",
        "_run_budget_wrapup_injected",
        "_skip_mcp_refresh",
    ] {
        state[k] = false.into();
    }
    for k in [
        "_run_budget_started_at",
        "_turn_started_at",
        "_current_tool",
        "_ephemeral_max_output_tokens",
        "_rate_limit_state",
    ] {
        state[k] = Value::Null;
    }
    for k in [
        "_session_activity_last_persist_mono",
        "_api_call_count",
        "_tool_snapshot_generation",
        "_or_cache_hits",
    ] {
        state[k] = 0.into();
    }
    state["_last_activity_ts"] = now.into();
    state["_last_activity_desc"] = "initializing".into();
    state["_last_activity_provenance"] = "unknown".into();
    state["run_budget_seconds"] = json!(normalize_run_budget_seconds(budget));
}

pub fn init_usage_state(state: &mut Value) {
    for k in [
        "_user_turn_count",
        "session_prompt_tokens",
        "session_completion_tokens",
        "session_total_tokens",
        "session_api_calls",
        "session_input_tokens",
        "session_output_tokens",
        "session_cache_read_tokens",
        "session_cache_write_tokens",
        "session_reasoning_tokens",
    ] {
        state[k] = 0.into();
    }
    for k in ["_is_user_initiated_turn", "_request_pressure_anchored"] {
        state[k] = false.into();
    }
    for k in [
        "_usage_anchor",
        "_turn_base_usage_anchor",
        "_turn_preflight_display_snapshot",
    ] {
        state[k] = Value::Null;
    }
    for k in ["_api_latency_history", "_api_output_history"] {
        state[k] = json!([]);
    }
}

pub fn init_agent(
    params: &Value,
    now: f64,
    new_session_id: impl FnOnce() -> String,
    detect_local_window: impl FnOnce() -> Option<u64>,
    set_current: impl FnOnce(&str) -> bool,
    set_fallback: impl FnOnce(&str, &str),
) -> Result<Value, &'static str> {
    if !params.is_object() {
        return Err("invalid initialization arguments");
    }
    let text = |key: &str| params[key].as_str().unwrap_or_default().trim();
    let provider = text("provider").to_ascii_lowercase();
    let url = text("base_url");
    let requested = text("requested_provider").to_ascii_lowercase();
    if provider == "nous" || requested == "nous" || (!url.is_empty() && !valid_endpoint(url)) {
        return Err("unsupported model route");
    }
    let mut state = copy_init_params(params);
    state["requested_provider"] = if requested.is_empty() {
        provider.clone()
    } else {
        requested
    }
    .into();
    state["provider"] = provider.into();
    state["base_url"] = url.into();
    state["session_cwd"] = json!(params["cwd"].as_str().filter(|v| !v.is_empty()));
    state["memory_notifications"] = "on".into();
    state["skip_background_review"] = json!(params["skip_background_review"] == true);
    state["log_prefix"] = if text("log_prefix").is_empty() {
        String::new()
    } else {
        format!("{} ", text("log_prefix"))
    }
    .into();
    state["suppress_status_output"] = false.into();
    state["_parent_session_id"] = params["parent_session_id"].clone();
    state["_session_messages"] = json!([]);
    state["_codex_reasoning_replay_enabled"] = true.into();
    state["_codex_reasoning_replay_rejected"] = false.into();
    state["_memory_write_origin"] = "assistant_tool".into();
    state["_memory_write_context"] = "foreground".into();
    init_turn_state(&mut state, &params["run_budget_seconds"], now);
    init_usage_state(&mut state);
    let local = parse_endpoint(url).is_some_and(|p| loopback(&p.host));
    let cfg = &params["model_config"];
    state["_ollama_num_ctx"] = json!(configure_ollama_num_ctx(
        cfg,
        cfg["context_length"].as_u64(),
        local,
        detect_local_window
    ));
    let chain:Vec<_>=fallback_entries(&params["fallback_model"]).into_iter().filter(|f|!f.provider.eq_ignore_ascii_case("nous")&&f.base_url.is_none_or(valid_endpoint)).map(|f|json!({"model":f.model,"provider":f.provider,"base_url":f.base_url,"api_mode":f.api_mode})).collect();
    state["_fallback_model"] = chain.first().cloned().unwrap_or_default();
    state["_fallback_chain"] = Value::Array(chain);
    state["_fallback_index"] = 0.into();
    state["_fallback_activated"] = false.into();
    let id = if text("session_id").is_empty() {
        new_session_id()
    } else {
        text("session_id").to_owned()
    };
    if id.trim().is_empty() || id.contains('\0') {
        return Err("invalid session id");
    }
    publish_session_id(
        &id,
        params["delegated_child"] == true,
        set_current,
        set_fallback,
    );
    state["session_id"] = id.into();
    Ok(state)
}
