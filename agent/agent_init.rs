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

fn int_value(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| v.as_bool().map(i64::from))
        .or_else(|| {
            v.as_f64()
                .filter(|n| n.is_finite() && n.abs() < i64::MAX as f64)
                .map(|n| n as i64)
        })
}
fn apply_agent_section(state: &mut Value, config: &Value) {
    use crate::native::json_truthy;
    let root = config_inputs::AgentCfg(config);
    let a = config_inputs::AgentSection(&config["agent"]);
    let m = config_inputs::ModelSection(&config["model"]);
    state["fast_auto_seconds"] = root.agent_fast_auto_seconds().clone();
    state["_skill_nudge_interval"] =
        json!(int_value(root.skills_creation_nudge_interval()).unwrap_or(10));
    state["budget_warning_ratio"] = json!(super::iteration_budget::normalize_budget_warning_ratio(
        a.budget_warning_ratio()
    ));
    state["_tool_use_enforcement"] = a.tool_use_enforcement().clone();
    state["_execution_guidance"] = a.execution_guidance().clone();
    state["_intent_ack_continuation"] = a.intent_ack_continuation().clone();
    if state["run_budget_seconds"].is_null() {
        state["run_budget_seconds"] = json!(normalize_run_budget_seconds(a.run_budget_seconds()))
    }
    let (enabled, cost) =
        super::empty_response_guard::resolve_guard_settings(a.empty_response_guard());
    state["_empty_guard_enabled"] = enabled.into();
    state["_empty_guard_cost_threshold_usd"] = cost.into();
    let verbosity = a
        .text_verbosity()
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    state["text_verbosity"] =
        json!(matches!(verbosity.as_str(), "low" | "medium" | "high").then_some(verbosity));
    for (key, v) in [
        ("_stall_guards", a.stall_guards()),
        ("_task_completion_guidance", a.task_completion_guidance()),
        (
            "_parallel_tool_call_guidance",
            a.parallel_tool_call_guidance(),
        ),
        ("_environment_probe", a.environment_probe()),
        ("_bot_mode_protocol", a.bot_mode_protocol()),
    ] {
        state[key] = json_truthy(v).into()
    }
    state["_session_title_hint"] = Value::Null;
    state["_platform_hint_overrides"] = config["platform_hints"]
        .as_object()
        .cloned()
        .unwrap_or_default()
        .into();
    state["_api_max_retries"] = int_value(a.api_max_retries()).unwrap_or(3).max(1).into();
    state["_auto_recovery_cycles"] = int_value(a.auto_recovery_cycles())
        .unwrap_or(5)
        .max(0)
        .into();
    let jit = m
        .lmstudio_load_mode()
        .as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("jit"));
    state["lmstudio_load_mode"] = json!(if jit { "jit" } else { "explicit" });
    let disabled = super::route_verdicts::streaming_off(m.streaming());
    state["_disable_streaming"] = disabled.into();
    state["_disable_streaming_seed"] = disabled.into();
    state["_stream_5xx_probe_ts"] = Value::Null;
}

pub fn parse_compression_config(
    config: &Value,
    model: &str,
    provider: &str,
    api_mode: Option<&str>,
) -> Result<Value, &'static str> {
    use super::compaction::{
        conversation_compression_checkpoint::refuse_checkpoint_required_on_codex_app_server,
        native_compaction::native_compaction_settings,
    };
    use crate::utils::env::is_truthy_value;
    let raw = &config["compression"];
    let cfg = config_inputs::Cfg(raw);
    let flag = |k: &str, default: bool| {
        raw.get(k).map_or(default, |v| {
            v == true
                || v == 1
                || v.as_str().is_some_and(|s| {
                    matches!(s.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
                })
        })
    };
    let float = |v: &Value| {
        v.as_f64()
            .or_else(|| v.as_str()?.trim().parse().ok())
            .filter(|n| n.is_finite())
            .ok_or("invalid compression ratio")
    };
    let global = float(cfg.threshold())?;
    let suggested = super::auxiliary_client::compression_threshold_for_model(
        model,
        provider,
        flag("codex_gpt55_autoraise", true),
    );
    let (threshold, notice) = resolve_compression_threshold(
        global,
        suggested,
        model,
        provider.trim().eq_ignore_ascii_case("openai-codex") && suggested != Some(0.75),
    );
    let checkpoint = is_truthy_value(cfg.checkpoint_required(), false);
    refuse_checkpoint_required_on_codex_app_server(checkpoint, api_mode)
        .map_err(|_| "compression.checkpoint_required is incompatible with codex_app_server")?;
    let (native, limit) = native_compaction_settings(raw);
    let thresholds: serde_json::Map<_, _> = raw["model_thresholds"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| v.is_number())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mode = cfg
        .codex_app_server_auto()
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let attempts = int_value(cfg.max_attempts())
        .filter(|n| *n > 0)
        .unwrap_or(3)
        .min(10);
    let strict = |v: &Value| int_value(v).ok_or("invalid compression count");
    let mut result = json!({
    "enabled":flag("enabled",true),"threshold":threshold,"autoraise_notice_enabled":flag("codex_gpt55_autoraise_notice",true),
    "threshold_tokens":raw.get("threshold_tokens").and_then(int_value).filter(|n|*n>0),
    "target_ratio":float(cfg.target_ratio())?,"max_attempts":attempts,
    "protect_last":strict(cfg.protect_last_n())?,"protect_first":strict(cfg.protect_first_n())?.max(0),
    "tail_mode":cfg.tail_mode().as_str().unwrap_or("lean").trim().to_ascii_lowercase(),
    "min_tail_users":int_value(cfg.min_tail_user_messages()).unwrap_or(1).max(1),
    "proactive_prune_tokens":int_value(cfg.proactive_prune_tokens()).unwrap_or(0).max(0),
    "proactive_prune_min_chars":int_value(cfg.proactive_prune_min_result_chars()).unwrap_or(8000),
    "proactive_prune_min_reclaim":int_value(cfg.proactive_prune_min_reclaim_tokens()).unwrap_or(4096).max(0),
    "abort_on_summary_failure":flag("abort_on_summary_failure",false),
    "model_thresholds":thresholds,"checkpoint_required":checkpoint,"in_place":true,
    "codex_app_server_auto":if matches!(mode.as_str(),"off"|"hermes"){mode.as_str()}else{"native"},
    "codex_responses_native":native,"codex_responses_compact_threshold":limit,
    "idle_compact_after_seconds":strict(cfg.idle_compact_after_seconds())?.max(0),
    "prepare_ahead":is_truthy_value(cfg.prepare_ahead(),true)
    });
    result["threshold_autoraised"] = notice.unwrap_or_default();
    Ok(result)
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
    let config = &params["config"];
    apply_agent_section(&mut state, config);
    if !state["reasoning_config"].is_object() {
        state["reasoning_config"] =
            crate::amateras_constants::resolve_reasoning_config(config, text("model"))
                .unwrap_or_default()
    }
    let mut compression = parse_compression_config(
        config,
        text("model"),
        state["provider"].as_str().unwrap_or_default(),
        params["api_mode"].as_str(),
    )?;
    state["_compression_threshold_autoraised"] = compression["threshold_autoraised"].take();
    super::compaction::native_compaction::apply_live_compaction_settings(
        &mut state,
        &config["compression"],
    );
    state["compression_enabled"] = compression["enabled"].clone();
    state["compression_checkpoint_required"] = compression["checkpoint_required"].clone();
    state["_compression_settings"] = compression;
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

crate::hermes_cli::config::readers! {
    AgentCfg {
        agent_fast_auto_seconds ["agent", "fast_auto_seconds"] => 60,
        tool_loop_guardrails => {},
        skills_creation_nudge_interval ["skills", "creation_nudge_interval"] => 10,
        providers,
        model => {},
        auxiliary_compression ["auxiliary", "compression"] => {},
        custom_providers,
    }
    MemConfig {
        nudge_interval => 10,
        memory_char_limit => 2200,
        user_char_limit => 1375,
        provider => "",
    }
    Cfg {
        threshold => 0.50,
        codex_app_server_auto => "native",
        micro_compact,
        target_ratio => 0.20,
        protect_last_n => 20,
        max_attempts => 3,
        protect_first_n => 3,
        checkpoint_required,
        tail_mode => "lean",
        min_tail_user_messages => 1,
        proactive_prune_tokens => 0,
        proactive_prune_min_result_chars => 8000,
        proactive_prune_min_reclaim_tokens => 4096,
        idle_compact_after_seconds => 0,
        prepare_ahead,
    }
    DefaultConfig {
        compression_threshold_tokens ["compression", "threshold_tokens"],
    }
    ModelCfg {
        base_url,
        provider,
        default,
    }
    CpModelCfg {
        context_length,
    }
    AuxCfg {
        context_length,
    }
    AgentSection {
        budget_warning_ratio,
        tool_use_enforcement => "auto",
        execution_guidance => "auto",
        run_budget_seconds,
        empty_response_guard,
        intent_ack_continuation => "auto",
        text_verbosity,
        stall_guards => true,
        task_completion_guidance => true,
        parallel_tool_call_guidance => true,
        environment_probe => true,
        bot_mode_protocol => true,
        api_max_retries => 3,
        auto_recovery_cycles => 5,
    }
    ModelSection {
        lmstudio_load_mode => "explicit",
        streaming => "true",
    }
}

pub fn matches_runtime_first_provider_ids(value: &str) -> bool {
    matches!(
        value,
        "auto" | "moa" | "vertex" | "google-vertex" | "vertex-ai" | "gcp-vertex" | "vertexai"
    )
}

pub fn matches_explicit_api_modes(value: &str) -> bool {
    matches!(
        value,
        "chat_completions"
            | "codex_responses"
            | "anthropic_messages"
            | "bedrock_converse"
            | "codex_app_server"
    )
}

crate::native::inputs::fields! {
    ClientKwargs {
        timeout,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url,
        extra_body,
        model => "",
        models,
        name => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    AgentCfg {
        agent || {},
    }
    AgentSection {
        api_max_retries => 3,
        auto_recovery_cycles => 5,
        budget_warning_ratio,
        empty_response_guard,
        execution_guidance => "auto",
        intent_ack_continuation => "auto",
        run_budget_seconds,
        text_verbosity || "",
        tool_use_enforcement => "auto",
    }
    CpEntry {
        base_url,
        models => {},
    }
    ModelSection {
        context_length,
    }
    Overrides {
        extra_body,
    }
}

crate::native::inputs::required! {
    Tool {
        function,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        checkpoint_required,
        codex_app_server_auto => "native",
        idle_compact_after_seconds => 0,
        max_attempts => 3,
        micro_compact,
        min_tail_user_messages => 1,
        prepare_ahead,
        proactive_prune_min_reclaim_tokens => 4096,
        proactive_prune_min_result_chars => 8000,
        proactive_prune_tokens => 0,
        protect_first_n => 3,
        protect_last_n => 20,
        tail_mode => "lean",
        target_ratio => 0.20,
        threshold => 0.50,
    }
    Entry {
        provider_key => "",
    }
    MemConfig {
        memory_char_limit => 2200,
        nudge_interval => 10,
        provider => "",
        user_char_limit => 1375,
    }
}

crate::native::inputs::assign! {
    ClientKwargs {
        set_args ["args"],
        set_base_url ["base_url"],
        set_command ["command"],
        set_default_query ["default_query"],
        set_timeout ["timeout"],
    }
    Kwargs {
        set_timeout ["timeout"],
    }
    Overrides {
        set_extra_body ["extra_body"],
    }
}

crate::native::inputs::normalized! {
    Cfg {
        tail_mode_strip_lower ["tail_mode"] trim_lower true false => "lean",
    }
    ClientKwargs {
        base_url_lower ["base_url"] lower true false => "",
    }
}
