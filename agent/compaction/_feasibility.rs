//! Auxiliary summarizer limits. Only caller-supplied, credential-free route
//! metadata is used. No client is constructed and no network probe is run.
use super::policy::{compute_tail_budget, compute_threshold, CompactionPolicy};
use serde_json::Value;

pub const MINIMUM_CONTEXT_LENGTH: usize = 64_000;

#[derive(Clone, Default)]
pub struct Route {
    pub provider: String,
    pub model: String,
    pub base_url: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RouteIdentity(Vec<String>);

/// The host provides a local view of auxiliary.compression, its named
/// providers, and the already configured primary and fallback routes.
/// Config methods never request credentials or create provider clients.
pub trait CompressionRoutes {
    fn compression_config(&self) -> Result<Value, String>;
    fn named_provider(&self, _name: &str) -> Result<Option<Route>, String> {
        Ok(None)
    }
    fn context_pin(&self, _model: &str, _url: &str) -> Result<Option<usize>, String> {
        Ok(None)
    }
    fn primary(&self) -> Result<Option<Route>, String>;
    fn configured_fallback(&self, _provider: &str) -> Result<Option<Route>, String> {
        Ok(None)
    }
    fn custom_providers(&self) -> Result<Vec<Value>, String> {
        Ok(Vec::new())
    }
    fn model_context_length(
        &self,
        route: &Route,
        configured: Option<usize>,
        _providers: &[Value],
    ) -> Result<usize, String> {
        if let Some(value) = configured {
            return Ok(value);
        }
        self.context_pin(&route.model, &route.base_url)?
            .ok_or_else(|| "Compression model context length is unknown".to_owned())
    }
    /// Clear both the live cooldown and its durable row, when present.
    fn clear_cooldown(&self) -> Result<(), String> {
        Ok(())
    }
    fn warning(&self, _message: &str) {}
    fn debug(&self, _message: &str) {}
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null | Value::Bool(false) => String::new(),
        Value::Number(n) if n.as_f64() == Some(0.) => String::new(),
        other => other.to_string(),
    }
}

pub fn compression_route_identity(routes: &dyn CompressionRoutes) -> RouteIdentity {
    fn read(routes: &dyn CompressionRoutes) -> Result<RouteIdentity, String> {
        let cfg = routes.compression_config()?;
        let mut fields = ["provider", "model", "base_url", "context_length"]
            .map(|key| text(&cfg[key]))
            .to_vec();
        let provider = fields[0].trim();
        let mut model = fields[1].clone();
        let mut url = fields[2].clone();
        if url.is_empty() {
            if matches!(provider, "" | "auto" | "main" | "custom") {
                return Ok(RouteIdentity(fields));
            }
            let named = routes.named_provider(provider)?.unwrap_or_default();
            url = named.base_url;
            if model.is_empty() {
                model.clone_from(&named.model);
            }
            fields.extend([url.clone(), named.model]);
        }
        let pin = if url.is_empty() || model.is_empty() {
            None
        } else {
            routes.context_pin(&model, &url)?
        };
        fields.push(
            pin.filter(|&n| n > 0)
                .map(|n| n.to_string())
                .unwrap_or_default(),
        );
        Ok(RouteIdentity(fields))
    }
    read(routes).unwrap_or_else(|_| {
        routes.debug("Compression route unreadable for the feasibility latch");
        RouteIdentity(vec!["unreadable".into()])
    })
}

pub struct Feasibility {
    pub main: Route,
    /// Unclamped policy for the current main model, updated on model switch.
    pub main_policy: CompactionPolicy,
    pub policy: CompactionPolicy,
    pub threshold_percent: f64,
    pub summary_target_ratio: Option<f64>,
    pub lean_tail: bool,
    pub aux_context_ceiling: Option<usize>,
    pub checked: bool,
    pub checked_route: Option<RouteIdentity>,
    pub startup_context_length: Option<usize>,
    pub startup_custom_providers: Vec<Value>,
    pub session_auxiliary: bool,
    pub compression_warning: Option<String>,
    last_notice: Option<String>,
}

impl Feasibility {
    pub fn new(main: Route, policy: CompactionPolicy) -> Self {
        Self {
            main,
            main_policy: policy,
            policy,
            threshold_percent: policy.threshold as f64 / policy.context_length.max(1) as f64,
            summary_target_ratio: Some(0.20),
            lean_tail: false,
            aux_context_ceiling: None,
            checked: false,
            checked_route: None,
            startup_context_length: None,
            startup_custom_providers: Vec::new(),
            session_auxiliary: false,
            compression_warning: None,
            last_notice: None,
        }
    }

    pub fn update_main(
        &mut self,
        main: Route,
        policy: CompactionPolicy,
        routes: &dyn CompressionRoutes,
    ) {
        self.main = main;
        self.main_policy = policy;
        self.reset_threshold();
        revalidate_compression_feasibility(self, routes);
    }

    fn reset_threshold(&mut self) {
        self.aux_context_ceiling = None;
        self.policy = self.main_policy;
        self.threshold_percent =
            self.policy.threshold as f64 / self.policy.context_length.max(1) as f64;
    }

    fn needs_probe(
        &mut self,
        routes: &dyn CompressionRoutes,
        route: &RouteIdentity,
    ) -> Result<bool, String> {
        if !self.checked {
            return Ok(true);
        }
        if self.checked_route.as_ref().is_none_or(|old| old == route) {
            return Ok(false);
        }
        routes.clear_cooldown()?;
        self.checked = false;
        if self.aux_context_ceiling.is_some() {
            self.reset_threshold();
        }
        Ok(true)
    }

    fn probe(
        &mut self,
        routes: &dyn CompressionRoutes,
        identity: RouteIdentity,
    ) -> Result<(), String> {
        check_compression_model_feasibility(self, routes)?;
        // Capture the identity from before resolution. Edits during a probe
        // must invalidate the latch on the next request.
        self.checked_route = Some(identity);
        self.checked = true;
        Ok(())
    }

    fn notice(&mut self, routes: &dyn CompressionRoutes, message: String) {
        if self.last_notice.as_deref() == Some(message.as_str()) {
            return;
        }
        routes.warning(&message);
        self.last_notice = Some(message.clone());
        self.compression_warning = Some(message);
    }
}

pub fn revalidate_compression_feasibility(state: &mut Feasibility, routes: &dyn CompressionRoutes) {
    state.checked = false;
    if state
        .probe(routes, compression_route_identity(routes))
        .is_err()
    {
        routes.debug("Compression feasibility re-check deferred to the next compaction");
    }
}

pub fn ensure_compression_feasibility_checked(
    state: &mut Feasibility,
    routes: &dyn CompressionRoutes,
    estimated_tokens: usize,
) -> Result<(), String> {
    let identity = compression_route_identity(routes);
    if state.needs_probe(routes, &identity)?
        && estimated_tokens >= MINIMUM_CONTEXT_LENGTH
        && state.probe(routes, identity).is_err()
    {
        routes.debug("Compression feasibility probe deferred to the first compaction");
    }
    Ok(())
}

pub fn lazy_compression_feasibility_check(
    state: &mut Feasibility,
    routes: &dyn CompressionRoutes,
) -> Result<(), String> {
    let identity = compression_route_identity(routes);
    if state.needs_probe(routes, &identity)? {
        state.probe(routes, identity)?;
    }
    Ok(())
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.),
        Value::Null => false,
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
        Value::String(v) => !v.is_empty(),
    }
}

/// Only direct user and assistant prose is offered to pre-compress memory.
/// Never strip tool calls from the agent's original message.
pub fn direct_messages_for_pre_compress_memory(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .filter_map(|message| {
            let role = message["role"].as_str()?;
            if !matches!(role, "user" | "assistant") || truthy(&message["_compressed_summary"]) {
                return None;
            }
            let mut direct = message.clone();
            if role == "assistant" && truthy(&message["tool_calls"]) {
                let content = &message["content"];
                if !content
                    .as_str()
                    .map_or_else(|| truthy(content), |s| !s.trim().is_empty())
                {
                    return None;
                }
                direct.as_object_mut()?.remove("tool_calls");
            }
            Some(direct)
        })
        .collect()
}

fn parse_route(raw: &str) -> Option<(String, String)> {
    if raw.bytes().any(|b| b <= 32) {
        return None;
    }
    let (scheme, rest) = raw.split('#').next()?.split_once("://")?;
    if !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let (user, host_port) = authority
        .rsplit_once('@')
        .map_or(("", authority), |(_, host)| {
            (&authority[..authority.len() - host.len()], host)
        });
    let (host, port) = if let Some(s) = host_port.strip_prefix('[') {
        let (host, suffix) = s.split_once(']')?;
        host.split('%').next()?.parse::<std::net::Ipv6Addr>().ok()?;
        (
            host,
            if suffix.is_empty() {
                ""
            } else {
                suffix.strip_prefix(':')?
            },
        )
    } else {
        host_port.split_once(':').unwrap_or((host_port, ""))
    };
    if host.is_empty() || host.contains(['[', ']']) {
        return None;
    }
    let name = host.split_once('%').map_or_else(
        || host.to_lowercase(),
        |(addr, zone)| format!("{}%{zone}", addr.to_lowercase()),
    );
    let mut endpoint = if name.contains(':') {
        format!("[{name}]")
    } else {
        name.clone()
    };
    if !port.is_empty() {
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = port.parse::<u16>().ok()?;
        if !matches!((scheme.as_str(), port), ("http", 80) | ("https", 443)) {
            endpoint.push_str(&format!(":{port}"));
        }
    }
    let path = if path.contains('?') {
        path
    } else {
        path.strip_suffix('/').unwrap_or(path)
    };
    Some((format!("{scheme}://{user}{endpoint}{path}"), name))
}

pub fn aux_inherits_main_route(main: &Route, aux_model: &str, aux_base_url: &str) -> bool {
    if main.model.trim().to_lowercase() != aux_model.trim().to_lowercase() {
        return false;
    }
    let normalized = |s: &str| {
        parse_route(s)
            .map(|(key, _)| key)
            .unwrap_or_else(|| s.into())
    };
    main.base_url.is_empty() || normalized(&main.base_url) == normalized(aux_base_url)
}

pub fn configured_compression_context_length(
    state: &Feasibility,
    routes: &dyn CompressionRoutes,
) -> Option<usize> {
    let Ok(cfg) = routes.compression_config() else {
        return state.startup_context_length;
    };
    let raw = &cfg["context_length"];
    raw.as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .or_else(|| raw.as_f64().filter(|&v| v >= 0.).map(|v| v as usize))
}

pub fn configured_custom_providers(
    state: &Feasibility,
    routes: &dyn CompressionRoutes,
) -> Vec<Value> {
    if !state.session_auxiliary {
        if let Ok(entries) = routes.custom_providers() {
            return entries;
        }
    }
    state.startup_custom_providers.clone()
}

fn tokens(n: usize) -> String {
    let raw = n.to_string();
    let mut label = String::new();
    for (i, c) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i) % 3 == 0 {
            label.push(',');
        }
        label.push(c);
    }
    label
}

pub fn lower_threshold_to_aux_context(
    state: &mut Feasibility,
    routes: &dyn CompressionRoutes,
    aux: &Route,
    context: usize,
) {
    let previous = state.policy.threshold;
    state.policy.threshold = context;
    state.aux_context_ceiling = Some(context);
    let window = state.policy.context_length;
    if state.lean_tail {
        state.policy.tail_budget = compute_tail_budget(window, context);
    } else if let Some(ratio) = state.summary_target_ratio {
        state.policy.tail_budget = (context as f64 * ratio) as usize;
    }
    let percent = if window == 0 {
        50
    } else {
        state.threshold_percent = context as f64 / window as f64;
        (state.threshold_percent * 100.) as usize
    };
    let ratio = percent as f64 / 100.;
    let recomputed = compute_threshold(
        state.policy.input_window,
        if window < 512_000 {
            ratio.max(0.75)
        } else {
            ratio
        },
    );
    let name = if state.main.model.is_empty() {
        "?"
    } else {
        &state.main.model
    };
    let main = if state.main.provider.is_empty() {
        name.to_owned()
    } else {
        format!("{name} ({})", state.main.provider)
    };
    let provider = if matches!(aux.provider.as_str(), "" | "auto") {
        parse_route(&aux.base_url)
            .map(|(_, name)| name)
            .unwrap_or_else(|| "auto".into())
    } else {
        aux.provider.clone()
    };
    let previous = tokens(previous);
    let size = tokens(context);
    let mut warning = format!(
        "⚠ Compression model {} ({provider}) context is {size} tokens, but the main model {main}'s compression threshold was {previous} tokens. Auto-lowered this session's threshold to {size} tokens so compression can run.\n",
        aux.model);
    if window == 0 || recomputed <= context {
        warning.push_str(&format!("  To make this permanent, edit config.yaml — either:\n  1. Use a larger compression model:\n       auxiliary:\n         compression:\n           model: <model-with-{previous}+-context>\n  2. Lower the compression threshold:\n       compression:\n         threshold: 0.{percent:02}"));
    } else {
        warning.push_str(&format!("  To make this permanent, use a larger compression model in config.yaml:\n       auxiliary:\n         compression:\n           model: <model-with-{previous}+-context>\n  (Lowering compression.threshold cannot help here — with {main}'s {}-token window, Amateras's small-context floor and output reservation would recompute the trigger to {} tokens, still above the compression model's {size}.)",
            tokens(window), tokens(recomputed)));
    }
    state.notice(routes, warning);
}

/// Return hard errors only for an unusably small known context. Failure
/// to look up optional local metadata must not abort a normal request.
pub fn check_compression_model_feasibility(
    state: &mut Feasibility,
    routes: &dyn CompressionRoutes,
) -> Result<(), String> {
    if !state.policy.enabled {
        return Ok(());
    }
    let provider = routes
        .compression_config()
        .ok()
        .map(|cfg| text(&cfg["provider"]))
        .unwrap_or_default();
    let mut aux = match routes.primary() {
        Ok(Some(route)) if !route.model.is_empty() => route,
        Err(_) => {
            routes.debug("Compression feasibility check failed while resolving the primary route");
            return Ok(());
        }
        _ => {
            match routes.configured_fallback(&provider) {
                Ok(Some(route)) if !route.model.is_empty() => route,
                Err(_) => {
                    routes.debug("Compression feasibility check failed while resolving the configured fallback");
                    return Ok(());
                }
                _ => {
                    let warning = if provider.is_empty() || provider == "auto" {
                        "⚠ No auxiliary LLM provider configured: Amateras has no helper model for summarising long chats, so older messages will be cut without a summary. Configure auxiliary.compression to add one.".into()
                    } else {
                        format!("⚠ Configured auxiliary compression provider '{provider}' is unavailable, so older messages in long chats will be cut without a summary. Sign in to that provider again, or change auxiliary.compression in your config.")
                    };
                    state.notice(routes, warning);
                    return Ok(());
                }
            }
        }
    };
    if aux.provider.is_empty() {
        aux.provider = provider;
    }
    let configured = configured_compression_context_length(state, routes);
    let context = if configured.is_none()
        && aux_inherits_main_route(&state.main, &aux.model, &aux.base_url)
    {
        state.policy.context_length
    } else {
        let mut lookup = aux.clone();
        if lookup.provider.is_empty() || lookup.provider == "auto" {
            lookup.provider.clone_from(&state.main.provider);
        }
        match routes.model_context_length(
            &lookup,
            configured,
            &configured_custom_providers(state, routes),
        ) {
            Ok(value) => value,
            Err(_) => {
                routes.debug("Compression feasibility check failed while resolving model limits");
                return Ok(());
            }
        }
    };
    if context != 0 && context < MINIMUM_CONTEXT_LENGTH {
        return Err(format!(
            "Auxiliary compression model {} has a context window of {} tokens, which is below the minimum {} required by Amateras Agent.  Choose a compression model with at least {}K context (set auxiliary.compression.model in config.yaml), or set auxiliary.compression.context_length to override the detected value if it is wrong.",
            aux.model, tokens(context),tokens(MINIMUM_CONTEXT_LENGTH),MINIMUM_CONTEXT_LENGTH/1000));
    }
    if context < state.policy.threshold {
        lower_threshold_to_aux_context(state, routes, &aux, context);
    } else if state.last_notice.is_some() {
        state.last_notice = None;
        state.compression_warning = None;
    }
    Ok(())
}

/// Replay the most recent diagnostic once a status callback becomes available.
pub fn replay_compression_warning(
    state: &Feasibility,
    callback: impl FnOnce(&str, &str) -> Result<(), String>,
) {
    if let Some(message) = state
        .compression_warning
        .as_deref()
        .filter(|s| !s.is_empty())
    {
        let _ = callback("lifecycle", message);
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
        model || "",
    }
}
