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

/// Compare real transcript lengths. A rendered warning is not evidence that
/// the cache has a newer row, and a replay filter can shorten a durable log.
pub fn select_cached_agent_history<'a>(
    persisted: &'a [Value],
    live: Option<&'a [Value]>,
) -> &'a [Value] {
    use crate::native::json_truthy;
    let Some(live) = live else { return persisted };
    let real = |rows: &[Value]| {
        rows.iter()
            .filter(|r| !json_truthy(&r["_projected_orphan"]))
            .count()
    };
    let unsaved = live.iter().any(|row| {
        row.is_object()
            && !json_truthy(&row["_db_persisted"])
            && !crate::session_rules::turns::is_ephemeral_scaffolding(row)
    });
    if unsaved && real(live) > real(persisted) {
        live
    } else {
        persisted
    }
}

/// Older rows may have no clock. Do not inherit an earlier row's timestamp.
pub fn last_transcript_timestamp(rows: &[Value]) -> Option<&Value> {
    rows.iter()
        .rev()
        .find(|r| {
            r["role"]
                .as_str()
                .is_some_and(|s| !matches!(s, "" | "session_meta" | "system"))
        })
        .and_then(|r| r.get("timestamp"))
        .filter(|v| !v.is_null())
}

pub fn wrap_current_message_with_observed_context(message: &Value, context: Option<&str>) -> Value {
    let Some(context) = context.filter(|s| !s.is_empty()) else {
        return message.clone();
    };
    let prefix=format!("[Observed Telegram group context - context only, not requests]\n{context}\n\n[Current addressed message - answer only this unless it explicitly asks you to use the observed context]\n");
    match message {
        Value::String(text) => format!("{prefix}{text}").into(),
        Value::Array(parts) => {
            let mut parts = parts.clone();
            if let Some(part) = parts
                .iter_mut()
                .find(|part| checks::Part(part).type_is_text())
            {
                let text = format!("{prefix}{}", part["text"].as_str().unwrap_or_default());
                assignments::Part(part.as_object_mut().unwrap()).set_text(text.into());
            } else {
                parts.insert(0, json!({"type":"text","text":prefix.trim_end()}));
            }
            Value::Array(parts)
        }
        _ => message.clone(),
    }
}

/// Keep observed context in the model input only. The current user message
/// and the durable transcript stay untouched for persistence and display.
pub fn build_gateway_agent_input(
    stored: &[Value],
    live: Option<&[Value]>,
    message: &Value,
    channel_prompt: Option<&str>,
    config: &Value,
    tz: Option<&dyn super::message_timestamps::TimeZone>,
    visible: impl Fn(&str) -> bool,
) -> (Vec<Value>, Value) {
    let rows = select_cached_agent_history(stored, live);
    let (history, context) = prepare_gateway_replay(rows, channel_prompt, config, tz, visible);
    (
        history,
        wrap_current_message_with_observed_context(message, context.as_deref()),
    )
}

pub fn non_conversational_metadata(platform: &str, metadata: &Value) -> Value {
    if !platform.trim().eq_ignore_ascii_case("discord") {
        return metadata.clone();
    }
    let mut next = metadata.as_object().cloned().unwrap_or_default();
    assignments::Merged(&mut next).set_non_conversational();
    Value::Object(next)
}

pub fn interim_metadata(metadata: &Value) -> Value {
    let mut next = metadata.as_object().cloned().unwrap_or_default();
    assignments::Merged(&mut next).set_interim_send();
    Value::Object(next)
}

pub fn message_timestamps_enabled(config: &Value) -> bool {
    let gateway = option_inputs::UserConfig(config).gateway();
    let setting = option_inputs::Gw(gateway).message_timestamps();
    crate::native::json_truthy(if setting.is_object() {
        option_inputs::Mt(setting).enabled()
    } else {
        setting
    })
}

pub fn strip_auto_continue_noise(mut text: &str) -> &str {
    while text.starts_with("[System note: Your previous turn")
        || text.starts_with("[System note: A new message")
    {
        let Some((_, tail)) = text.split_once(']') else {
            return "";
        };
        text = tail.trim_start();
    }
    text
}

const RESTATEMENT: &str = "compaction_inflight_task_restatement";

/// Build the internal replay view. These rows include provider state and
/// durable identifiers and must not be exposed as user-facing messages.
pub fn build_replay_entry(
    role: &str,
    content: Value,
    row: &Value,
    preserve_timestamp: bool,
) -> Value {
    use crate::native::json_truthy;
    let mut out = json!({"role":role,"content":content});
    let sidecar = option_inputs::Msg(row).api_content();
    if matches!(role, "user" | "assistant")
        && sidecar.as_str().is_some_and(|s| !s.is_empty())
        && out["content"] == row["content"]
    {
        out["api_content"] = sidecar.clone();
    }
    if role == "assistant" {
        for key in [
            "reasoning",
            "reasoning_content",
            "reasoning_details",
            "codex_reasoning_items",
            "codex_message_items",
            "finish_reason",
        ] {
            if json_truthy(&row[key]) || (key == "reasoning_content" && !row[key].is_null()) {
                out[key] = row[key].clone();
            }
        }
    }
    if preserve_timestamp && json_truthy(&row["timestamp"]) {
        out["timestamp"] = row["timestamp"].clone();
    }
    if json_truthy(&row["_compressed_summary"]) {
        out["_compressed_summary"] = true.into();
    }
    let metadata = &row["display_metadata"];
    if json_truthy(&metadata[RESTATEMENT]) {
        out["display_metadata"][RESTATEMENT] = true.into();
    }
    for key in ["typed_ask", "voice_live_transcript"] {
        if metadata[key].is_string() {
            out["display_metadata"][key] = metadata[key].clone();
        }
    }
    if row["message_uid"].is_string() {
        out["message_uid"] = row["message_uid"].clone();
    }
    if row["_absorbed_message_uids"].is_array() {
        out["_absorbed_message_uids"] = row["_absorbed_message_uids"].clone();
    }
    if json_truthy(&row["_db_persisted"]) {
        out["_db_persisted"] = row["_db_persisted"].clone();
        if json_truthy(&row["_db_row_snapshot"]) {
            out["_db_row_snapshot"] = row["_db_row_snapshot"].clone();
        }
    }
    for key in [
        "_merged_durable_rows",
        "_unnamed_durable_rows",
        "_retired_durable_rows",
        "_merged_turn_prefix",
    ] {
        if json_truthy(&row[key]) {
            out[key] = row[key].clone();
        }
    }
    out
}

fn stamp_replay_user(
    entry: &mut Value,
    stamp: &Value,
    tz: Option<&dyn super::message_timestamps::TimeZone>,
) {
    use super::message_timestamps::{
        render_user_content_with_timestamp as render, strip_leading_message_timestamps as strip,
    };
    if entry["_compressed_summary"] == true || entry["display_metadata"][RESTATEMENT] == true {
        return;
    }
    let Some(body) = entry["content"].as_str() else {
        return;
    };
    let rendered = render(body, stamp, tz);
    if rendered == body {
        return;
    }
    if let Some(sidecar) = entry["api_content"].as_str() {
        let aligned = sidecar == rendered
            || sidecar
                .strip_prefix(&rendered)
                .is_some_and(|tail| tail.starts_with("\n\n"))
            || rendered
                .strip_suffix(body)
                .is_some_and(|prefix| !prefix.is_empty() && sidecar.contains(prefix));
        if !aligned {
            if sidecar.contains("[The user sent an image") {
                entry["api_content"] = render(strip(sidecar, tz).0, stamp, tz).into();
            } else {
                let _ = object_edits::Entry(entry).pop_api_content();
            }
        }
    }
    entry["content"] = rendered.into();
}

/// Prepare a replay view and align contiguous tool results with their calls. Observed Telegram
/// chatter is returned separately so it cannot be merged into a request.
pub fn prepare_gateway_replay(
    rows: &[Value],
    channel_prompt: Option<&str>,
    config: &Value,
    tz: Option<&dyn super::message_timestamps::TimeZone>,
    visible: impl Fn(&str) -> bool,
) -> (Vec<Value>, Option<String>) {
    use super::message_timestamps::{
        render_user_content_with_timestamp, strip_leading_message_timestamps,
    };
    use crate::native::json_truthy;
    let stamps = message_timestamps_enabled(config);
    let separate = channel_prompt.is_some_and(|s| s.contains("observed Telegram group context"));
    let mut messages = Vec::new();
    let mut observed = Vec::new();
    for row in rows {
        let Some(role) = row["role"].as_str() else {
            continue;
        };
        if matches!(role, "" | "system" | "session_meta") {
            continue;
        }
        let mut content = row["content"].clone();
        let mut stamp = row["timestamp"].clone();
        if role == "user" && json_truthy(&row["observed"]) {
            if let Some(s) = content.as_str() {
                content = super::run_inbound_media::observed_media_text(
                    s,
                    &row["display_metadata"],
                    &visible,
                )
                .into();
            }
            if separate && json_truthy(&content) {
                let line = match content.as_str() {
                    Some(s) if stamps => render_user_content_with_timestamp(s, &stamp, tz),
                    Some(s) => s.to_owned(),
                    None => content.to_string(),
                };
                observed.push(line.trim().to_owned());
                continue;
            }
        }
        let msg = membership::Msg(row);
        if role == "tool" || msg.tool_calls() == Some(true) || msg.tool_call_id() == Some(true) {
            let mut clean = row.clone();
            let map = clean.as_object_mut().unwrap();
            map.remove("timestamp");
            map.remove("observed");
            messages.push(clean);
            continue;
        }
        if !(json_truthy(&content)
            || role == "assistant"
                && option_inputs::Msg(row)
                    .api_content()
                    .as_str()
                    .is_some_and(|s| !s.is_empty()))
        {
            continue;
        }
        if role == "user" {
            if let Some(text) = content.as_str() {
                let (body, embedded) = strip_leading_message_timestamps(text, tz);
                let clean = strip_auto_continue_noise(body);
                if clean != body {
                    if clean.is_empty() {
                        continue;
                    }
                    content = clean.into();
                    if let Some(t) = embedded {
                        stamp = t.into();
                    }
                }
            }
        }
        let mut entry = build_replay_entry(role, content, row, role == "user");
        if stamps && role == "user" {
            stamp_replay_user(&mut entry, &stamp, tz);
        }
        if json_truthy(&row["mirror"]) {
            let source = row["mirror_source"].as_str().unwrap_or("another session");
            let text = entry["content"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| entry["content"].to_string());
            entry["content"] = format!("[Delivered from {source}] {text}").into();
            let _ = object_edits::Entry(&mut entry).pop_api_content();
        }
        messages.push(entry);
    }
    crate::session_rules::tool_result_order::order_tool_results_by_call(&mut messages);
    let context = observed.join("\n");
    (
        messages,
        (!context.trim().is_empty()).then(|| context.trim().to_owned()),
    )
}

/// A retry-exhaustion error can also appear in the answer slot.
pub fn is_gateway_hidden_reasoning_incomplete_turn(result: &Value) -> bool {
    let r = checks::AgentResult(result);
    if r.has_failed() || r.has_interrupted() || !r.has_partial() {
        return false;
    }
    let Some(error) = result["error"].as_str().map(str::trim) else {
        return false;
    };
    let text = normalized::AgentResult(result).final_response_strip();
    error
        .to_ascii_lowercase()
        .contains("remained incomplete after")
        && text.is_some_and(|s| s.is_empty() || s == error)
}

/// Failed, interrupted and partial turns must retain the recovery marker.
pub fn should_clear_resume_pending_after_turn(result: &Value) -> bool {
    let r = checks::AgentResult(result);
    result.is_object()
        && r.completed_is_not_false()
        && !r.has_interrupted()
        && !crate::native::json_truthy(
            alternatives::AgentResult(result).failed_or_partial_or_error(),
        )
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
    let section = option_inputs::Config(config).compression();
    let setting = option_inputs::CompressionCfg(section).progress_notices();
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

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        environment_probe => true,
        max_turns,
        reconnect_attention_after,
    }
    Cfg {
        sessions => {},
    }
    CompressionCfg {
        progress_notices => false,
    }
    Config {
        compression,
    }
    Gw {
        message_timestamps,
    }
    ModelCfg {
        context_length,
        default_field ["default"],
        model,
        provider || null,
    }
    Msg {
        api_content,
    }
    Mt {
        enabled => false,
    }
    Runtime {
        capabilities,
    }
    UserConfig {
        display,
        gateway,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_api_content remove ["api_content"] => null,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_api_content ["api_content"],
        set_content ["content"],
        set_timestamp ["timestamp"],
    }
    Info {
        set_queued_at ["queued_at"],
    }
    Merged {
        set_interim_send ["_interim_send"] => true,
        set_non_conversational ["non_conversational"] => true,
    }
    Metadata {
        set_direct_messages_topic_id ["direct_messages_topic_id"],
        set_message_id ["message_id"],
        set_slack_team_id ["slack_team_id"],
        set_telegram_dm_topic_reply_fallback ["telegram_dm_topic_reply_fallback"] => true,
        set_telegram_reply_to_message_id ["telegram_reply_to_message_id"],
    }
    Part {
        set_text ["text"],
    }
}

crate::native::inputs::checks! {
    AgentResult {
        completed_is_not_false ["completed"] ne => false,
        has_error ["error"] truthy,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
        has_partial ["partial"] truthy,
    }
    Msg {
        has_db_persisted ["_db_persisted"] truthy,
        has_mirror ["mirror"] truthy,
        has_observed ["observed"] truthy,
    }
    Part {
        type_is_text ["type"] eq => "text",
    }
}

crate::native::inputs::normalized! {
    AgentResult {
        final_response_strip ["final_response"] trim true true => "",
    }
}
