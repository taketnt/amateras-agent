//! Per-session authorization for a single, explicitly configured MCP server.
//! The model sees a normalized tool name. A remembered grant also binds the
//! raw server, operation, configuration identity and exact final arguments.
use super::{
    call_failures::CallFailure,
    models::{mcp_server_enabled, ToolFilterPolicy},
    schema::mcp_prefixed_tool_name,
};
use crate::approval::{
    context::{ApprovalContext, ScopedGate},
    gate::Choice,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

const SCOPE: &str = "__amateras_mcp_scope";
pub const UTILITIES: &[&str] = &[
    "connect",
    "ping",
    "list_tools",
    "list_resources",
    "read_resource",
    "list_prompts",
    "get_prompt",
    "list_event_types",
    "subscribe_event",
    "unsubscribe_event",
    "sampling",
    "elicitation",
];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetrySafety {
    PreDispatch,
    SafeReadOnly,
    UnsafeNoReplay,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Full,
    Untrusted,
}
pub fn normalize_server_trust(value: &Value) -> Trust {
    if value
        .as_str()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("full"))
    {
        Trust::Full
    } else {
        Trust::Untrusted
    }
}
pub fn classify_retry_safety(trust: Trust, hint: bool, exc: Option<&CallFailure>) -> RetrySafety {
    if exc.is_some_and(CallFailure::never_dispatched) {
        RetrySafety::PreDispatch
    } else if trust == Trust::Full && hint {
        RetrySafety::SafeReadOnly
    } else {
        RetrySafety::UnsafeNoReplay
    }
}
pub fn trust_approval_key(server: &str, tool: &str) -> String {
    format!("mcp:{server}/{tool}")
}
pub fn is_secret_argument_name(key: &str) -> bool {
    let k = key.to_ascii_lowercase().replace(['_', '-', ' '], "");
    k == "key"
        || [
            "password",
            "passwd",
            "secret",
            "token",
            "authorization",
            "apikey",
            "privatekey",
            "cookie",
            "credentials",
            "signature",
            "proxyaccess",
            "sessionid",
        ]
        .iter()
        .any(|part| k.contains(*part))
}
fn mask(value: &Value, depth: u32) -> Value {
    if depth > 32 {
        return json!("***");
    }
    match value {
        Value::Object(obj) => Value::Object(
            obj.iter()
                .filter(|(k, _)| *k != SCOPE)
                .map(|(k, v)| {
                    let hidden = is_secret_argument_name(k) && !v.is_null() && v != "";
                    (
                        k.clone(),
                        if hidden {
                            json!("***")
                        } else {
                            mask(v, depth + 1)
                        },
                    )
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(|v| mask(v, depth + 1)).collect()),
        Value::String(s) => {
            let low = s.to_ascii_lowercase();
            if [
                "bearer ",
                "basic ",
                "sk-",
                "ghp_",
                "github_pat_",
                "authorization:",
                "password=",
                "api_key=",
                "token=",
                "xoxb-",
                "private key",
            ]
            .iter()
            .any(|v| low.contains(*v))
                || (s.contains("://") && s.contains(['?', '@']))
            {
                json!("***")
            } else {
                Value::String(
                    s.chars()
                        .map(|c| {
                            if matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                                '�'
                            } else {
                                c
                            }
                        })
                        .collect(),
                )
            }
        }
        _ => value.clone(),
    }
}
pub fn mask_secret_fields(value: &Value) -> Value {
    mask(value, 0)
}
pub fn format_trust_gate_arguments(args: &Value) -> String {
    let raw = serde_json::to_string_pretty(&mask_secret_fields(args)).unwrap_or_default();
    let suffix = "\n... [arguments truncated]";
    if raw.chars().count() <= 1200 {
        return raw;
    }
    format!(
        "{}{}",
        raw.chars().take(1200 - suffix.len()).collect::<String>(),
        suffix
    )
}
pub fn valid_identifier(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 256
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}
#[derive(Default)]
pub struct CircuitBreaker {
    failures: u32,
    opened: Option<Instant>,
    only_application: bool,
}
impl CircuitBreaker {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.failures >= 3
            && self
                .opened
                .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return Err(if self.only_application {
                "MCP server rejected repeated calls. Check arguments before retrying."
            } else {
                "MCP server unavailable. Wait before retrying."
            });
        }
        Ok(())
    }
    pub fn record(&mut self, success: bool, application: bool) {
        if success {
            *self = Self::default();
            return;
        }
        self.only_application = application && (self.failures == 0 || self.only_application);
        self.failures = self.failures.saturating_add(1);
        if self.failures >= 3 {
            self.opened = Some(Instant::now());
        }
    }
}
fn digest(config: &Value) -> String {
    format!("{:x}", Sha256::digest(config.to_string().as_bytes()))
}
pub struct McpPolicy {
    gate: ScopedGate,
    server: String,
    identity: String,
    trust: Trust,
    filter: ToolFilterPolicy,
    registered: HashSet<String>,
    events: bool,
    pub(crate) breaker: CircuitBreaker,
}
impl McpPolicy {
    pub fn new(
        session: &str,
        server: &str,
        config: &Value,
        approvals: &Value,
        mut prompt: impl FnMut(&str, &Value, bool) -> Choice + Send + 'static,
    ) -> Result<Self, &'static str> {
        if !valid_identifier(server) || !config.is_object() || !mcp_server_enabled(config) {
            return Err("invalid or disabled MCP server");
        }
        if config
            .get("enabled")
            .is_some_and(|v| !super::models::parse_boolish(v, false))
            || config
                .get("disabled")
                .is_some_and(|v| super::models::parse_boolish(v, true))
        {
            return Err("unverifiable MCP server status");
        }
        if let Some(tools) = config.get("tools") {
            if !tools.is_object() {
                return Err("invalid MCP tool filter");
            }
            for k in ["include", "exclude"] {
                if let Some(v) = tools.get(k) {
                    if v.as_str().is_none_or(|s| s.trim().is_empty())
                        && !v.as_array().is_some_and(|a| {
                            a.iter()
                                .all(|i| i.as_str().is_some_and(|s| !s.trim().is_empty()))
                        })
                    {
                        return Err("invalid MCP tool names");
                    }
                }
            }
        }
        let trust = normalize_server_trust(&config["trust"]);
        let mut approvals = approvals.clone();
        let rules = approvals
            .get_mut("tools")
            .and_then(Value::as_object_mut)
            .ok_or("missing MCP tool policy")?;
        if trust == Trust::Untrusted {
            for rule in rules.values_mut() {
                if rule
                    .as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("allow"))
                {
                    *rule = json!("ask")
                }
            }
        }
        let server_display = server.to_owned();
        let gate = ScopedGate::new(session, &approvals, move |name, args, permanent| {
            let mut display = mask_secret_fields(args);
            display[SCOPE] = json!({"server":server_display,"operation":args[SCOPE]["operation"]});
            prompt(name, &display, permanent)
        })?;
        Ok(Self {
            gate,
            server: server.into(),
            identity: digest(config),
            trust,
            filter: ToolFilterPolicy::from_raw(&config["tools"]),
            registered: HashSet::new(),
            events: super::models::parse_boolish(&config["events"], false),
            breaker: CircuitBreaker::default(),
        })
    }
    pub fn with_storage(
        mut self,
        db: Connection,
        tenant: &str,
        user: &str,
        connection: &str,
    ) -> Result<Self, &'static str> {
        self.gate = self.gate.with_storage(db, tenant, user, connection)?;
        Ok(self)
    }
    pub fn matches_config(&self, config: &Value) -> bool {
        self.identity == digest(config)
    }
    pub fn server(&self) -> &str {
        &self.server
    }
    pub fn trust(&self) -> Trust {
        self.trust
    }
    pub fn allows(&self, tool: &str) -> bool {
        self.registered.contains(tool)
    }
    pub fn register_tools(&mut self, names: &[String]) -> Result<(), &'static str> {
        self.registered.clear();
        let mut seen = HashMap::new();
        let mut candidates = HashSet::new();
        for op in UTILITIES {
            seen.insert(
                mcp_prefixed_tool_name(&self.server, op).to_ascii_lowercase(),
                op.to_string(),
            );
        }
        for name in names {
            if !valid_identifier(name) {
                return Err("invalid MCP tool name");
            }
            let key = mcp_prefixed_tool_name(&self.server, name).to_ascii_lowercase();
            if seen.insert(key, name.clone()).is_some() {
                return Err("ambiguous MCP operation name");
            }
            if self.filter.allows(name) {
                candidates.insert(name.clone());
            }
        }
        self.registered = candidates;
        Ok(())
    }
    fn scoped(
        &self,
        tool: &str,
        args: &Value,
        utility: bool,
    ) -> Result<(String, Value), &'static str> {
        if !args.is_object() || args.get(SCOPE).is_some() {
            return Err("invalid MCP arguments");
        }
        if utility {
            if !UTILITIES.contains(&tool) {
                return Err("unknown MCP operation");
            }
            if matches!(
                tool,
                "list_event_types" | "subscribe_event" | "unsubscribe_event"
            ) && !self.events
            {
                return Err("MCP events disabled");
            }
        } else if !self.registered.contains(tool) {
            return Err("unregistered or filtered MCP operation");
        }
        let mut scoped = args.clone();
        scoped[SCOPE] = json!({"server":self.server,"operation":tool,"configuration":self.identity,"utility":utility});
        Ok((mcp_prefixed_tool_name(&self.server, tool), scoped))
    }
    pub fn authorize(
        &mut self,
        ctx: &ApprovalContext,
        tool: &str,
        args: &Value,
    ) -> Result<(), &'static str> {
        let (name, scoped) = self.scoped(tool, args, false)?;
        self.gate.authorize(ctx, &name, &scoped)
    }
    pub fn authorize_utility(
        &mut self,
        ctx: &ApprovalContext,
        tool: &str,
        args: &Value,
    ) -> Result<(), &'static str> {
        let (name, scoped) = self.scoped(tool, args, true)?;
        self.gate.authorize(ctx, &name, &scoped)
    }
    pub fn revoke(&mut self, tool: &str, args: &Value, utility: bool) -> Result<(), &'static str> {
        let (name, scoped) = self.scoped(tool, args, utility)?;
        self.gate.revoke(&name, &scoped)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        tool_costs,
        spend_limit,
        cost_unit,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ToolCost {
        low: f64,
        high: f64,
        note: String => "",
    }
}

crate::native::records::labels! {
    RetrySafety {
        PreDispatch => "pre_dispatch",
        SafeReadOnly => "safe_read_only",
        UnsafeNoReplay => "unsafe_no_replay",
    }
}

pub const TRUST_GATE_ARGUMENTS_MAX_CHARS: usize = 1_200;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        note => "",
    }
}

crate::native::inputs::required! {
    Managed {
        trust,
    }
    Native {
        trust,
    }
    Value {
        credits,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Managed {
        trust ["trust"],
    }
    Native {
        trust ["trust"],
    }
    Portable {
        trust ["trust"],
    }
    Value {
        credits ["credits"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        cost_unit,
        spend_limit,
        tool_costs,
    }
    Doc {
        mcp_servers,
    }
}
