//! Coordinate gateway startup, message intake and shutdown for an authenticated host.
use super::{
    platform_env::PublicEnv,
    run_inbound::{handle_message, Admission, Intake},
    run_mcp_startup::DiscoveryQueue,
    run_runtime::Runtime,
    run_runtime_init::{init_lifecycle_state, init_runtime_settings, Lifecycle, RuntimeSettings},
    run_runtime_listener::{start_gateway_runtime_api, Listener},
    run_shutdown::{stop_impl, Teardown},
    run_startup::Startup,
    session_state::SessionState,
};
use serde_json::{json, Value};
use std::{collections::HashSet, io, path::Path, time::Duration};
/// A retry-exhaustion error can also appear in the answer slot.
pub fn is_gateway_hidden_reasoning_incomplete_turn(result: &Value) -> bool {
    use crate::native::json_truthy;
    let r = result_inputs::AgentResult(result);
    if json_truthy(r.failed()) || json_truthy(r.interrupted()) || !json_truthy(r.partial()) {
        return false;
    }
    let Some(error) = result["error"].as_str().map(str::trim) else {
        return false;
    };
    let text = r.final_response().as_str().map(str::trim);
    error
        .to_ascii_lowercase()
        .contains("remained incomplete after")
        && text.is_some_and(|s| s.is_empty() || s == error)
}

/// Failed, interrupted and partial turns must retain the recovery marker.
pub fn should_clear_resume_pending_after_turn(result: &Value) -> bool {
    use crate::native::json_truthy;
    let r = result_inputs::AgentResult(result);
    result.is_object()
        && r.completed() != false
        && !json_truthy(r.interrupted())
        && !json_truthy(alternatives::AgentResult(result).failed_or_partial_or_error())
}

/// Keep the first unpersisted row across a chain of follow-ups.
pub fn preserve_queued_followup_history_offset(current: &Value, mut followup: Value) -> Value {
    if let (Some(offset), Some(obj)) =
        (current["history_offset"].as_i64(), followup.as_object_mut())
    {
        if obj
            .get("history_offset")
            .and_then(Value::as_i64)
            .is_none_or(|next| next > offset)
        {
            obj.insert("history_offset".into(), offset.into());
        }
    }
    followup
}

/// Per-profile housekeeping parameters. The host owns the store and clock.
#[derive(Debug, PartialEq)]
pub struct RetentionPlan {
    pub archive_idle_days: Option<f64>,
    pub min_interval_hours: u32,
    pub prune: Option<PrunePlan>,
}
#[derive(Debug, PartialEq)]
pub struct PrunePlan {
    pub retention_days: u32,
    pub min_vacuum_interval_days: u32,
    pub vacuum: bool,
}
pub fn retention_plan(config: &Value) -> Result<Option<RetentionPlan>, &'static str> {
    let s = config_inputs::SessCfg(&config["sessions"]);
    // A malformed flag cannot authorize a destructive operation.
    let archive = s.auto_archive() == true;
    let prune = s.auto_prune() == true;
    if !archive && !prune {
        return Ok(None);
    }
    let count = |v: &Value| {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .or_else(|| v.as_str()?.trim().parse::<u32>().ok())
            .ok_or("invalid session retention interval")
    };
    let archive_idle_days = if archive {
        let v = s.auto_archive_days();
        Some(
            v.as_f64()
                .or_else(|| v.as_str()?.trim().parse().ok())
                .filter(|n| n.is_finite() && *n > 0.)
                .ok_or("invalid session archive age")?,
        )
    } else {
        None
    };
    let prune = if prune {
        let retention_days = count(s.retention_days())?;
        if retention_days == 0 {
            return Err("session retention must be positive");
        }
        Some(PrunePlan {
            retention_days,
            min_vacuum_interval_days: count(s.min_vacuum_interval_days())?,
            vacuum: s.vacuum_after_prune() == true,
        })
    } else {
        None
    };
    Ok(Some(RetentionPlan {
        archive_idle_days,
        min_interval_hours: count(s.min_interval_hours())?,
        prune,
    }))
}

pub struct GatewayRunner<T> {
    pub settings: RuntimeSettings,
    pub lifecycle: Lifecycle,
    pub runtime: Runtime<T>,
    pub startup: Startup,
    pub discovery: DiscoveryQueue,
    pub listener: Option<Listener>,
    pub running_agents: HashSet<String>,
}
impl<T> GatewayRunner<T> {
    pub fn new(
        home: &Path,
        config: &Value,
        env: &PublicEnv,
        timing_defaults: (f64, f64),
    ) -> io::Result<Self> {
        let home = home.canonicalize()?;
        let settings = init_runtime_settings(&home, config, env, timing_defaults);
        Ok(Self {
            settings,
            lifecycle: init_lifecycle_state(config),
            runtime: Runtime::new(home, config["multiplex_profiles"] == true),
            startup: Startup::default(),
            discovery: DiscoveryQueue::default(),
            listener: None,
            running_agents: HashSet::new(),
        })
    }
    pub fn start_private_api(&mut self, config: &Value) -> io::Result<bool> {
        if self.lifecycle.shutdown.startup_should_abort() {
            return Ok(false);
        }
        if self.listener.is_some() {
            return Ok(true);
        }
        let Some(listener) = start_gateway_runtime_api(
            config,
            None,
            false,
            Duration::ZERO,
            || self.lifecycle.shutdown,
            |_| {},
        )?
        else {
            return Ok(false);
        };
        self.runtime.descriptor["api_origin"] = json!(listener.api.api_origin);
        self.listener = Some(listener);
        Ok(true)
    }
    pub fn handle_inbound(
        &mut self,
        event: &mut Value,
        state: &SessionState,
        admission: &Admission,
        hooks: &[Value],
    ) -> Intake {
        let result = handle_message(event, state, admission, hooks);
        if result == Intake::StartupQueue {
            self.startup.queue_startup_restore_event(event.clone())
        }
        result
    }
    pub fn running_agent_count(&self) -> usize {
        self.running_agents.len()
    }
    pub fn status_action_label(&self) -> &'static str {
        if self.lifecycle.shutdown.restart {
            "restart"
        } else {
            "shutdown"
        }
    }
    pub fn update_runtime_status(
        &self,
        state: &str,
        active_agents: usize,
        describe: impl FnOnce() -> Vec<Value>,
    ) -> Value {
        json!({"gateway_state":state,"exit_reason":self.lifecycle.exit_reason,"restart_requested":self.lifecycle.shutdown.restart,"active_agents":active_agents,"active_work":(state=="draining").then(describe)})
    }
    pub fn stop<H: Teardown>(&mut self, host: &mut H, timeout: Duration) -> Result<(), H::Error> {
        self.runtime.descriptor["state"] = json!("draining");
        stop_impl(
            host,
            &mut self.lifecycle.shutdown,
            &self.lifecycle.naps,
            timeout,
        )?;
        self.lifecycle.guards.watchdog.take();
        self.listener.take();
        self.lifecycle.running = false;
        self.runtime.descriptor["state"] = json!("stopped");
        Ok(())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new(
            "AMATERAS_GATEWAY_PLATFORM_CONNECT_TIMEOUT",
            InputType::Number,
            None,
        ),
        Input::new("AMATERAS_MAX_ITERATIONS", InputType::Text, None),
        Input::new("GATEWAY_ALLOW_ALL_USERS", InputType::Flag, None),
        Input::new("TERMINAL_CWD", InputType::Text, None),
        Input::new("TERMINAL_DOCKER_VOLUMES", InputType::Text, None),
        Input::new("TERMINAL_ENV", InputType::Text, None),
        Input::new("VIRTUAL_ENV", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        compression,
    }
    CompressionCfg {
        progress_notices => false,
    }
    UserConfig {
        display,
        gateway,
    }
    AgentCfg {
        environment_probe => true,
        max_turns,
        reconnect_attention_after,
    }
    Cfg {
        sessions => {},
    }
    TaskCfg {
        provider => "",
    }
    LocalCfg {
        terminal => {},
        auxiliary => {},
        agent => {},
        sessions => {},
        display => {},
        timezone => "",
        security => {},
        gateway => {},
        network => {},
    }
    SecurityCfg {
        redact_secrets,
    }
    GatewayCfg {
        trust_recent_files_seconds,
    }
    NetworkCfg {
        force_ipv4,
    }
    LocalModelCfg {
        default,
        provider,
    }
    ModelCfg {
        default,
        model,
        context_length,
        provider,
        base_url,
    }
    SessCfg {
        auto_archive => false,
        auto_prune => false,
        auto_archive_days => 3,
        min_interval_hours => 24,
        retention_days => 90,
        min_vacuum_interval_days => 30,
        vacuum_after_prune => true,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct GatewayModelContext {
        model: String,
        provider: String,
        base_url: String,
        context_length: i64,
        context_source: String,
    }
}

crate::native::failure::named! {
    MultiplexConfigError: ["RuntimeError", "Exception"],
    HygieneTurnHoldExceeded: ["Exception"],
}

/// Warn only for messaging platforms that deliver files from the host.
/// An explicit mount is a configuration hint, not proof of readability.
pub fn needs_docker_media_warning(backend: &str, platforms: &[&str], volumes_json: &str) -> bool {
    if !backend.trim().eq_ignore_ascii_case("docker")
        || !platforms
            .iter()
            .any(|p| !matches!(*p, "local" | "api_server" | "webhook" | ""))
    {
        return false;
    }
    let volumes = serde_json::from_str::<Vec<serde_json::Value>>(volumes_json).unwrap_or_default();
    !volumes
        .iter()
        .filter_map(serde_json::Value::as_str)
        .any(|spec| {
            DOCKER_VOLUME_SPEC_PATTERN
                .captures(spec)
                .and_then(|fields| fields.name("container"))
                .is_some_and(|path| matches_docker_media_output_container_paths(path.as_str()))
        })
}

pub fn matches_docker_media_output_container_paths(value: &str) -> bool {
    matches!(value, "/output" | "/outputs")
}

pub fn matches_gateway_raw_text_platforms(value: &str) -> bool {
    matches!(
        value,
        "local" | "api_server" | "webhook" | "msgraph_webhook"
    )
}

pub const ORDERED_ASSISTANT_REPLAY_FIELDS: &[&str] = &[
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
    "finish_reason",
];

pub const ORDERED_TURN_STACK_DUMP_FRAME_MARKERS: &[&str] = &[
    "run_conversation",
    "run_sync",
    "_run_sync_with_timeout_lifecycle",
    "finalize_turn",
    "end_turn",
    "run_in_session",
    "_hmwa_resolve_session",
    "_hmwa_prepare_turn",
    "_handle_message_with_agent",
];

pub fn matches_transient_network_error_class_names(value: &str) -> bool {
    matches!(
        value,
        "TimedOut"
            | "NetworkError"
            | "ReadError"
            | "WriteError"
            | "ConnectError"
            | "ConnectTimeout"
            | "ReadTimeout"
            | "WriteTimeout"
            | "PoolTimeout"
            | "RemoteProtocolError"
            | "ServerDisconnectedError"
            | "ClientConnectorError"
            | "ClientOSError"
    )
}

/// Consecutive failures back off across turns and transcript rotations.
/// A non-positive threshold disables escalation without stopping retries.
pub fn reconnect_attention_after_secs(config: &Value) -> f64 {
    let raw = config_inputs::AgentCfg(&config["agent"]).reconnect_attention_after();
    raw.as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or_else(|| {
            crate::hermes_cli::config_defaults::default_config()["agent"]
                ["reconnect_attention_after"]
                .as_f64()
                .expect("agent reconnect threshold")
        })
}

pub fn hygiene_cooldown_for_failure(streak: u64, base: f64) -> f64 {
    let multiplier = match streak {
        0 | 1 => 1.,
        2 => 3.,
        _ => 9.,
    };
    (base * multiplier).min(HYGIENE_COOLDOWN_MAX_SECONDS)
}
pub const HYGIENE_TURNHOLD_RETRY_SECONDS: f64 = 60.;

pub fn compression_progress_notices_enabled(config: &Value) -> bool {
    let setting = &config["compression"]["progress_notices"];
    setting == true
        || setting.as_u64() == Some(1)
        || setting.as_str().is_some_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes" | "on"
            )
        })
}

crate::native::patterns::compiled!(
    DOCKER_VOLUME_SPEC_PATTERN,
    r#"^(?P<host>.+):(?P<container>/[^:]+?)(?::(?P<options>[^:]+))?$"#
);

crate::native::inputs::fields! {
    Extra {
        dm_policy,
        group_policy,
    }
    Message {
        db_persisted ["_db_persisted"],
    }
    Msg {
        content,
        db_persisted ["_db_persisted"],
        display_metadata,
        mirror,
        mirror_source => "another session",
        observed,
        role,
        timestamp,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    AgentResult {
        api_calls => 0,
        completed,
        failed,
        failure_reason || "",
        final_response || "",
        interrupted,
        partial,
    }
    Data {
        custom_providers,
        model => {},
    }
    Entry {
        api_content,
    }
    Info {
        queued_at,
    }
    Part {
        text => "",
        type_field ["type"],
    }
    Record {
        start_time,
    }
}

pub const AGENT_CACHE_MAX_SIZE: usize = 128;
pub const AGENT_CACHE_IDLE_TTL_SECS: f64 = 3600.0;
pub const PLATFORM_CONNECT_TIMEOUT_SECS_DEFAULT: f64 = 30.0;
pub const TELEGRAM_CONNECT_TIMEOUT_SECS_DEFAULT: f64 = 180.0;
pub const TELEGRAM_INITIAL_CONNECT_TIMEOUT_SECS_DEFAULT: f64 = 45.0;
pub const ADAPTER_DISCONNECT_TIMEOUT_SECS_DEFAULT: f64 = 5.0;
pub const STALL_NOTIFY_SEND_TIMEOUT_SECONDS: f64 = 15.0;
pub const GATEWAY_PROXY_SSE_BUFFER_MAX_CHARS: usize = 16 * 1024 * 1024;
pub const HYGIENE_COOLDOWN_MAX_SECONDS: f64 = 3600.0;
pub const AUTO_CONTINUE_FRESHNESS_SECS_DEFAULT: usize = 60 * 60;
pub const STARTUP_RESTORE_DRAIN_TIMEOUT_SECS_DEFAULT: f64 = 30.0;
pub const STARTUP_WARMUP_TIMEOUT_SECS_DEFAULT: f64 = 20.0;
pub const EXECUTOR_QUIESCE_TIMEOUT: f64 = 2.0;
pub const RECONNECT_BACKOFF_CAP: u32 = 300;
pub const CRON_SHUTDOWN_DRAIN_TIMEOUT: f64 = 65.0;
pub const HOUSEKEEPING_SHUTDOWN_DRAIN_TIMEOUT: f64 = 35.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        exception,
        future,
        task,
    }
    CurrentResult {
        history_offset,
    }
    Display {
        platforms,
    }
    Evt {
        command => "unknown",
        message => "",
        output => "",
        suppressed => 0,
        type_field ["type"] => "completion",
    }
    FallbackEntry {
        model || "default",
        provider || "unknown",
    }
    FollowupResult {
        history_offset,
    }
    ModelCfg {
        base_url || null,
    }
    Route {
        provider,
        runtime_resolved ["_runtime_resolved"],
    }
    Runtime {
        api_mode,
        args || [],
        base_url,
        command,
        provider,
        requested_provider,
    }
    SessionRow {
        system_prompt,
    }
}

crate::native::inputs::required! {
    AgentCfg {
        max_turns,
    }
    Entry {
        content,
    }
    FallbackEntry {
        model,
    }
    Msg {
        timestamp,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    AgentCfg {
        max_turns ["max_turns"],
    }
    Msg {
        tool_call_id ["tool_call_id"],
        tool_calls ["tool_calls"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    AgentResult {
        failed_or_partial_or_error ["failed", "partial", "error"],
    }
    Context {
        future_or_task ["future", "task"],
    }
    ModelCfg {
        default_or_model ["default", "model"],
    }
}
