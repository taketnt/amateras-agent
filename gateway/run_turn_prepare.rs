//! Prepare a fenced gateway turn. Runtime selection handles route metadata only.
use super::{
    message_timestamps::{
        coerce_message_timestamp, render_user_content_with_timestamp,
        strip_leading_message_timestamps, TimeZone,
    },
    response_filters::display_kind_for_event,
    run_inbound_media::durable_user_text,
    run_turn_hygiene::{HygieneAction, HygieneSettings},
    run_turn_setup_guard::{start_hook_context, SetupEnd},
    session_display::TurnDisplay,
    session_state::SessionState,
    turn_lease::{SessionTurnLeaseRegistry, TurnLeaseTimeoutError, TurnLeaseToken},
};
use serde_json::{json, Value};
use std::time::Duration;
#[derive(Debug)]
pub enum PrepareError {
    RouteMoved,
    Stopped(SetupEnd),
    LeaseTimeout(TurnLeaseTimeoutError),
    HistoryUnavailable,
    CompressionPending,
    Refused,
    InvalidIdentity,
    UnavailableModel,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Route {
    pub model: String,
    pub provider: String,
    pub api_mode: String,
    pub route_id: String,
}
impl Route {
    fn overlay(&mut self, row: &Value) {
        let field = |k: &str| row[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        if let Some(m) = row
            .as_str()
            .or_else(|| field("model"))
            .or_else(|| field("default"))
        {
            self.model = m.into()
        }
        if let Some(p) = field("provider") {
            if self.provider != p {
                self.api_mode.clear();
                self.route_id.clear()
            }
            self.provider = p.into()
        }
        if let Some(mode) = field("api_mode") {
            self.api_mode = mode.into()
        }
        if let Some(id) = field("route_id") {
            self.route_id = id.into()
        }
    }
    pub fn apply_to_hygiene(&self, hs: &mut HygieneSettings, same_endpoint: bool) {
        if !same_endpoint || hs.model != self.model || hs.provider != self.provider {
            hs.context_length = None
        }
        hs.model = self.model.clone();
        hs.provider = self.provider.clone()
    }
}
pub fn resolve_session_agent_runtime(
    state: &mut SessionState,
    config: &Value,
    policy: Option<&Value>,
    channel: Option<&Value>,
    allowed: impl Fn(&Route) -> bool,
) -> Result<Route, PrepareError> {
    let mut route = Route::default();
    route.overlay(&config["model"]);
    if let Some(policy) = policy {
        route.overlay(policy)
    } else {
        if let Some(channel) = channel {
            route.overlay(channel)
        }
        if let Some(session) = state.conversation.model_override.as_ref() {
            route.overlay(session)
        }
    }
    if route.model.is_empty() {
        route.model = state.conversation.last_resolved_model.clone()
    }
    if route.model.trim().is_empty() || route.provider.trim().is_empty() || !allowed(&route) {
        return Err(PrepareError::UnavailableModel);
    }
    state.conversation.last_resolved_model = route.model.clone();
    Ok(route)
}
pub fn resolve_session(
    event: &mut Value,
    derived_key: &str,
    entry: &Value,
    stopped_claim_lineage: Option<&[String]>,
) -> Result<String, PrepareError> {
    let metadata = &event["metadata"];
    let expected = metadata["gateway_session_key"]
        .as_str()
        .unwrap_or("")
        .trim();
    let strict = metadata["gateway_session_strict"] == true;
    let pinned = metadata["gateway_session_id"].as_str().unwrap_or("").trim();
    let sid = entry["session_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(PrepareError::RouteMoved)?;
    if derived_key.is_empty()
        || entry["session_key"] != derived_key
        || (!expected.is_empty() && derived_key != expected)
        || (strict && (expected.is_empty() || pinned != sid))
        || stopped_claim_lineage.is_some_and(|lineage| !lineage.iter().any(|id| id == sid))
    {
        return Err(PrepareError::RouteMoved);
    }
    if !strict && event["internal"] != true {
        event["_unsaved_touch"] = json!(derived_key)
    }
    Ok(sid.into())
}
pub fn open_session(entry: &mut Value, state: &mut SessionState) -> (bool, bool) {
    let reset = entry["was_auto_reset"] == true;
    let fresh = entry["is_fresh_reset"] == true;
    if reset {
        state.conversation.clear();
        entry["was_auto_reset"] = json!(false)
    }
    if fresh {
        entry["is_fresh_reset"] = json!(false)
    }
    (
        reset,
        reset
            || fresh
            || (!entry["created_at"].is_null() && entry["created_at"] == entry["updated_at"]),
    )
}
pub fn apply_message_timestamp(
    event: &Value,
    text: &str,
    timestamps: bool,
    tz: Option<&dyn TimeZone>,
    exists: impl Fn(&str) -> bool,
) -> (String, Option<String>, Option<f64>) {
    if text.is_empty() {
        return (String::new(), None, None);
    }
    let (clean, embedded) = strip_leading_message_timestamps(text, tz);
    let persisted = durable_user_text(event, clean, exists);
    let stamp = coerce_message_timestamp(&event["timestamp"], tz).or(embedded);
    let rendered = if timestamps {
        render_user_content_with_timestamp(clean, &json!(stamp), tz)
    } else {
        clean.into()
    };
    (rendered, Some(persisted), stamp)
}
pub fn persistence_namespace(event: &Value) -> Option<Value> {
    let src = &event["source"];
    let id = match &event["message_id"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    Some(json!([
        src["platform"],
        src["profile"],
        src["scope_id"],
        src["chat_id"],
        src["thread_id"],
        id
    ]))
}
pub struct PreparedTurn {
    pub history: Vec<Value>,
    pub context_prompt: String,
    pub message_text: String,
    pub persist_user_message: Option<String>,
    pub persist_user_timestamp: Option<f64>,
    pub persist_user_display_kind: Option<String>,
    pub persistence_session_id: String,
    pub persistence_owner: String,
    pub title_user_message: Option<String>,
    pub hook_context: Value,
    pub deferred_holder: Option<String>,
    pub lease: TurnLeaseToken,
}
impl PreparedTurn {
    /// Reconstruct only the provider input. The persisted user text,
    /// timestamps and title remain those captured at admission.
    pub fn agent_input(
        &self,
        live: Option<&[Value]>,
        channel_prompt: Option<&str>,
        config: &Value,
        tz: Option<&dyn super::message_timestamps::TimeZone>,
        visible: impl Fn(&str) -> bool,
    ) -> (Vec<Value>, Value) {
        super::run::build_gateway_agent_input(
            &self.history,
            live,
            &Value::String(self.message_text.clone()),
            channel_prompt,
            config,
            tz,
            visible,
        )
    }
}
pub struct TurnInput<'a> {
    pub key: &'a str,
    pub quick_key: &'a str,
    pub generation: u64,
    pub lease_timeout: Option<Duration>,
    pub stopped_lineage: Option<&'a [String]>,
    pub display: &'a TurnDisplay,
    pub timezone: Option<&'a dyn TimeZone>,
    pub timestamps: bool,
    pub private: bool,
}
pub trait PrepareHost {
    fn current(&self, key: &str, generation: u64) -> Result<(), SetupEnd>;
    fn opened(
        &mut self,
        event: &Value,
        entry: &Value,
        reset: bool,
        new: bool,
    ) -> Result<String, PrepareError>;
    fn mark_active(
        &mut self,
        event: &mut Value,
        key: &str,
        sid: &str,
    ) -> Result<bool, PrepareError>;
    fn save_touch(&mut self, key: &str) -> Result<(), PrepareError>;
    fn private_turn_may_start(&self, key: &str) -> bool;
    fn history(&mut self, sid: &str) -> Result<Vec<Value>, PrepareError>;
    fn hygiene(&mut self, sid: &str, event: &Value, history: &[Value]) -> HygieneAction;
    fn inbound_text(
        &mut self,
        state: &mut SessionState,
        event: &mut Value,
        history: &[Value],
    ) -> Option<String>;
    fn path_exists(&self, path: &str) -> bool;
    /// Derive a stable owner from the scoped namespace, or a fresh owner for a keyless turn.
    fn owner(&self, namespace: Option<Value>) -> Option<String>;
    fn sidecar_notes(&self, event: &Value, entry: &Value, history: &[Value]) -> Vec<String>;
}
/// Caller owns the outer setup guard and marker cleanup. The lease drops on every early return.
pub fn prepare_turn(
    host: &mut impl PrepareHost,
    leases: &SessionTurnLeaseRegistry,
    state: &mut SessionState,
    entry: &mut Value,
    event: &mut Value,
    input: &TurnInput<'_>,
) -> Result<PreparedTurn, PrepareError> {
    let check = |h: &dyn PrepareHost| {
        h.current(input.quick_key, input.generation)
            .map_err(PrepareError::Stopped)
    };
    check(host)?;
    if state.persistent.run_generation != input.generation {
        return Err(PrepareError::RouteMoved);
    }
    let sid = resolve_session(event, input.key, entry, input.stopped_lineage)?;
    let (reset, new) = open_session(entry, state);
    let prompt = host.opened(event, entry, reset, new)?;
    let title = event["text"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let kind = display_kind_for_event(input.display, event);
    let lease = leases
        .acquire(&sid, input.quick_key, input.generation, input.lease_timeout)
        .map_err(PrepareError::LeaseTimeout)?
        .ok_or(PrepareError::InvalidIdentity)?;
    check(host)?;
    let marked = !input.private && host.mark_active(event, input.key, &sid)?;
    if !marked && event["_unsaved_touch"] == input.key {
        host.save_touch(input.key)?
    }
    event["_unsaved_touch"] = Value::Null;
    check(host)?;
    if input.private && !host.private_turn_may_start(input.key) {
        return Err(PrepareError::HistoryUnavailable);
    }
    let mut loaded = host.history(&sid)?;
    let mut action = host.hygiene(&sid, event, &loaded);
    if matches!(action, HygieneAction::Reload) {
        check(host)?;
        loaded = host.history(&sid)?;
        action = host.hygiene(&sid, event, &loaded);
    }
    let (history, deferred_holder) = match action {
        HygieneAction::Ready(h) => (h, None),
        HygieneAction::Defer { history, holder } => (history, Some(holder)),
        HygieneAction::RequestCompression | HygieneAction::Hold | HygieneAction::Reload => {
            return Err(PrepareError::CompressionPending)
        }
    };
    check(host)?;
    let owner = host
        .owner(persistence_namespace(event))
        .filter(|s| !s.trim().is_empty())
        .ok_or(PrepareError::InvalidIdentity)?;
    let text = host
        .inbound_text(state, event, &history)
        .ok_or(PrepareError::Refused)?;
    let (message_text, persist_user_message, persist_user_timestamp) =
        apply_message_timestamp(event, &text, input.timestamps, input.timezone, |path| {
            host.path_exists(path)
        });
    check(host)?;
    state
        .conversation
        .sidecar_notes
        .extend(host.sidecar_notes(event, entry, &history));
    event["_amateras_run_generation"] = json!(input.generation);
    let hook_context = start_hook_context(&event["source"], &sid, &message_text);
    Ok(PreparedTurn {
        history,
        context_prompt: if event["source"]["platform"] == "local" {
            String::new()
        } else {
            prompt
        },
        message_text,
        persist_user_message,
        persist_user_timestamp,
        persist_user_display_kind: kind,
        persistence_session_id: sid,
        persistence_owner: owner,
        title_user_message: title,
        hook_context,
        deferred_holder,
        lease,
    })
}

crate::hermes_cli::config::readers! {
    Config {
        gateway_runtime,
    }
}

impl Route {
    /// Bind the rotation-stable key only after resolving the live session.
    pub fn prepare_hygiene<'a>(
        &self,
        store:&'a crate::persistence::sqlite::authority::coordination::SQLiteCoordinationRepository,
        entry: &'a Value,
        key: &'a str,
        state: &SessionState,
        config: &Value,
        same_endpoint: bool,
    ) -> Result<super::run_turn_hygiene::HygieneSession<'a>, PrepareError> {
        let sid = entry["session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(PrepareError::RouteMoved)?;
        if key.is_empty() || entry["session_key"] != key {
            return Err(PrepareError::RouteMoved);
        }
        let mut settings = super::run_turn_hygiene::hygiene_settings(config);
        self.apply_to_hygiene(&mut settings, same_endpoint);
        Ok(super::run_turn_hygiene::HygieneSession {
            store,
            key,
            sid,
            generation: state.persistent.run_generation,
            settings,
        })
    }
}

crate::native::inputs::fields! {
    RuntimeKwargs {
        provider,
        request_overrides || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        gateway_runtime || {},
    }
    FallbackEntry {
        model || "default",
        provider || "unknown",
    }
    GatewayRuntime {
        provider,
    }
    Override {
        model,
    }
    OverrideRuntime {
        provider,
    }
    Runtime {
        provider,
    }
}

crate::native::inputs::required! {
    FallbackEntry {
        model,
    }
    Override {
        base_url,
        provider,
    }
    Route {
        model,
    }
    Runtime {
        api_mode,
        args,
        base_url,
        capabilities,
        command,
        provider,
        requested_provider,
    }
    UnavailableOverride {
        provider,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    EventMetadata {
        gateway_completion_ids,
        gateway_proven_session_id || "",
        gateway_session_id || "",
        gateway_session_key || "",
        gateway_session_strict,
    }
    Frozen {
        model || {},
    }
    Primary {
        model,
        provider,
    }
    UnavailableOverride {
        model,
    }
}

crate::native::inputs::edits! {
    RuntimeKwargs {
        pop_fallback_notice remove ["_fallback_notice"] => null,
        pop_model remove ["model"] => null,
    }
}

crate::native::inputs::assign! {
    Captured {
        set_result ["result"],
    }
    Config {
        set_gateway_runtime ["gateway_runtime"],
    }
    Route {
        set_request_overrides ["request_overrides"],
        set_service_tier ["service_tier"],
    }
    Runtime {
        set_args ["args"],
        set_capabilities ["capabilities"],
        set_fallback_active ["fallback_active"],
    }
}

crate::native::inputs::checks! {
    EventMetadata {
        has_gateway_session_strict ["gateway_session_strict"] truthy,
    }
}

crate::native::inputs::normalized! {
    EventMetadata {
        gateway_session_id_strip ["gateway_session_id"] trim true true => "",
        gateway_session_key_strip ["gateway_session_key"] trim true true => "",
    }
    Override {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}
