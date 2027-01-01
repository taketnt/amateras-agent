//! MCP configuration and host-owned runtime state. No connection is opened here.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
pub const DEFAULT_CONNECT_TIMEOUT: u64 = 60;
pub const DEFAULT_TOOL_TIMEOUT: f64 = 300.0;
pub const MAX_RECONNECT_RETRIES: usize = 5;
pub const MAX_INITIAL_CONNECT_RETRIES: usize = 3;
pub const MAX_BACKOFF_SECONDS: u64 = 60;
pub const MCP_LIST_MAX_PAGES: usize = 50;
pub const CIRCUIT_BREAKER_THRESHOLD: u32 = 3;
pub const CIRCUIT_BREAKER_COOLDOWN_SEC: u64 = 60;
pub const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
pub fn mcp_field<'a>(obj: &'a Value, snake: &str, camel: &str) -> &'a Value {
    obj.get(snake).unwrap_or(&obj[camel])
}
pub fn exact_mcp_identifier(value: &str) -> &str {
    value
}
pub fn env_ref_name(s: &str) -> &str {
    s.trim().strip_prefix("env:").unwrap_or(s).trim()
}
pub fn parse_boolish(value: &Value, default: bool) -> bool {
    if let Some(b) = value.as_bool() {
        return b;
    }
    if let Some(n) = value.as_f64() {
        return n != 0.0;
    }
    match value
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "y" | "yes" | "true" | "on" | "1" | "enabled" => true,
        "n" | "no" | "false" | "off" | "0" | "disabled" => false,
        _ => default,
    }
}
pub fn mcp_server_enabled(cfg: &Value) -> bool {
    parse_boolish(&cfg["enabled"], true) && !parse_boolish(&cfg["disabled"], false)
}
pub fn write_mcp_server_enabled(cfg: &mut Value, on: bool) {
    if let Some(m) = cfg.as_object_mut() {
        m.insert("enabled".into(), on.into());
        m.remove("disabled");
    }
}
pub fn get_lifecycle_seconds(cfg: &Value, key: &str) -> Option<f64> {
    let raw = if cfg[key].is_null() {
        &cfg["lifecycle"][key]
    } else {
        &cfg[key]
    };
    raw.as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.0)
}
pub fn resolve_tool_timeout(cfg: &Value) -> f64 {
    get_lifecycle_seconds(cfg, "timeout").unwrap_or(DEFAULT_TOOL_TIMEOUT)
}
pub fn jittered(seconds: f64, sample: f64) -> f64 {
    (seconds * (0.8 + sample.clamp(0.0, 1.0) * 0.4)).max(0.0)
}
pub fn sanitize_error(text: &str) -> String {
    let clean:String=text.chars().filter(|c|!matches!(*c as u32,0xe0000..=0xe007f|0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x206f|0xfeff)).collect();
    let low = clean.to_ascii_lowercase();
    if [
        "ghp_",
        "sk-",
        "bearer",
        "token",
        "api_key",
        "password",
        "secret",
        "key=",
        "authorization",
        "cookie",
        "client_key",
        "://",
    ]
    .iter()
    .any(|k| low.contains(*k))
    {
        return "[REDACTED]".into();
    }
    clean
        .chars()
        .filter(|c| !c.is_control())
        .take(1024)
        .collect()
}
pub fn canonical_digest(v: &Value) -> String {
    use std::fmt::Write;
    let mut data = String::new();
    for c in v.to_string().chars() {
        if (' '..='~').contains(&c) {
            data.push(c);
        } else {
            for u in c.encode_utf16(&mut [0; 2]).iter() {
                let _ = write!(data, "\\u{u:04x}");
            }
        }
    }
    format!("{:x}", Sha256::digest(data.as_bytes()))
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolFilterMode {
    #[default]
    Unrestricted,
    DenyAll,
    Allow,
    Deny,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolFilterPolicy {
    pub mode: ToolFilterMode,
    pub patterns: Vec<String>,
}
impl ToolFilterPolicy {
    pub fn from_raw(raw: &Value) -> Self {
        for (k, mode) in [
            ("include", ToolFilterMode::Allow),
            ("exclude", ToolFilterMode::Deny),
        ] {
            let patterns: Vec<String> = match &raw[k] {
                Value::String(s) => vec![s.clone()],
                Value::Array(a) => a
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| x.to_string())
                    })
                    .collect(),
                _ => continue,
            };
            if !patterns.is_empty() {
                return Self { mode, patterns };
            }
            if mode == ToolFilterMode::Allow {
                return Self {
                    mode: ToolFilterMode::DenyAll,
                    patterns,
                };
            }
        }
        Self::default()
    }
    pub fn allows(&self, name: &str) -> bool {
        match self.mode {
            ToolFilterMode::Unrestricted => true,
            ToolFilterMode::DenyAll => false,
            mode => {
                super::schema::matches_name_filter(name, &self.patterns)
                    == (mode == ToolFilterMode::Allow)
            }
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct TransportIdentity {
    pub transport: &'static str,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub cwd: Option<String>,
    pub auth_mode: &'static str,
    pub protocol: String,
    pub extra_digest: String,
}
#[derive(Clone, PartialEq)]
pub struct ViewPolicy {
    pub enabled: bool,
    pub tool_policy: ToolFilterPolicy,
    pub tools_digest: String,
    pub timeout_s: f64,
    pub trust: &'static str,
    pub required: bool,
    pub parallel_calls: bool,
    pub costs_digest: String,
}
#[derive(Clone, PartialEq)]
pub struct ServerSpec {
    pub name: String,
    pub transport_identity: TransportIdentity,
    pub view_policy: ViewPolicy,
}
impl ServerSpec {
    pub fn from_config(name: &str, cfg: &Value) -> Self {
        let mut identity = cfg.clone();
        let mut costs = serde_json::Map::new();
        if let Some(obj) = identity.as_object_mut() {
            for k in [
                "enabled",
                "tools",
                "timeout",
                "trust",
                "required",
                "supports_parallel_tool_calls",
            ] {
                obj.remove(k);
            }
            for k in [
                "tool_costs",
                "default_tool_cost",
                "spend_limit",
                "cost_currency",
            ] {
                if let Some(v) = obj.remove(k) {
                    costs.insert(k.into(), v);
                }
            }
        }
        let field = |k: &str| cfg[k].as_str().filter(|v| !v.is_empty()).map(str::to_owned);
        let command = field("command");
        let url = field("url");
        let transport = if url.is_some() {
            "http"
        } else if command.is_some() {
            "stdio"
        } else {
            "unknown"
        };
        let auth_mode = if cfg["auth"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("oauth"))
        {
            "oauth"
        } else if cfg["headers"].as_object().is_some_and(|h| !h.is_empty()) {
            "bearer"
        } else {
            "none"
        };
        let args = cfg["args"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| {
                a.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| a.to_string())
            })
            .collect();
        let transport_identity = TransportIdentity {
            transport,
            command,
            args,
            url,
            cwd: field("cwd"),
            auth_mode,
            protocol: field("protocol")
                .unwrap_or_else(|| "auto".into())
                .trim()
                .to_ascii_lowercase(),
            extra_digest: canonical_digest(&identity),
        };
        let view_policy = ViewPolicy {
            enabled: mcp_server_enabled(cfg),
            tool_policy: ToolFilterPolicy::from_raw(&cfg["tools"]),
            tools_digest: if cfg["tools"].is_null() {
                String::new()
            } else {
                canonical_digest(&cfg["tools"])
            },
            timeout_s: resolve_tool_timeout(cfg),
            trust: if cfg["trust"].is_null()
                || cfg["trust"]
                    .as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("full"))
            {
                "full"
            } else {
                "untrusted"
            },
            required: parse_boolish(&cfg["required"], false),
            parallel_calls: parse_boolish(&cfg["supports_parallel_tool_calls"], false),
            costs_digest: if costs.is_empty() {
                String::new()
            } else {
                canonical_digest(&Value::Object(costs))
            },
        };
        Self {
            name: name.into(),
            transport_identity,
            view_policy,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct ServerKey {
    pub name: String,
    pub scope: Option<String>,
}
impl ServerKey {
    pub fn new(name: &str, scope: Option<&str>) -> Self {
        Self {
            name: name.into(),
            scope: scope.map(str::to_owned),
        }
    }
}
#[derive(Default)]
pub struct Errors {
    pub count: u32,
    pub opened: Option<Instant>,
    pub all_application: bool,
}
#[derive(Default)]
pub struct McpRuntimeStore {
    pub servers: BTreeMap<ServerKey, ServerSpec>,
    pub connecting: BTreeSet<ServerKey>,
    pub lazy_configs: BTreeMap<ServerKey, Value>,
    pub errors: BTreeMap<ServerKey, Errors>,
    pub adopted: BTreeMap<(ServerKey, String), String>,
}
impl McpRuntimeStore {
    pub fn resolve_server_key(
        &self,
        name: &str,
        scope: Option<&str>,
        profile: Option<&str>,
    ) -> ServerKey {
        let own = ServerKey::new(name, scope);
        for candidate in [scope, profile] {
            if candidate.is_none() && scope.is_some() {
                continue;
            }
            let k = ServerKey::new(name, candidate);
            if self.servers.contains_key(&k)
                || self.lazy_configs.contains_key(&k)
                || self.connecting.contains(&k)
            {
                return k;
            }
            if let Some(s) = candidate {
                if let Some(((key, _), _)) = self.adopted.iter().find(|((key, who), digest)| {
                    who == s
                        && key.name == name
                        && self
                            .servers
                            .get(key)
                            .is_some_and(|spec| &spec.transport_identity.extra_digest == *digest)
                }) {
                    return key.clone();
                }
            }
        }
        own
    }
    pub fn check_call_admission(
        &self,
        key: &ServerKey,
        scope: Option<&str>,
        expected: &TransportIdentity,
    ) -> bool {
        self.servers.get(key).is_some_and(|s| {
            s.view_policy.enabled
                && &s.transport_identity == expected
                && (key.scope.as_deref() == scope
                    || scope.is_some_and(|who| {
                        self.adopted.get(&(key.clone(), who.into())) == Some(&expected.extra_digest)
                    }))
        })
    }
    pub fn bump_server_error(&mut self, key: ServerKey, application: bool) {
        let state = self.errors.entry(key).or_default();
        state.count = state.count.saturating_add(1);
        state.all_application = application && (state.count == 1 || state.all_application);
        if state.count >= CIRCUIT_BREAKER_THRESHOLD {
            state.opened = Some(Instant::now());
        }
    }
    pub fn reset_server_error(&mut self, key: &ServerKey) {
        self.errors.remove(key);
    }
    pub fn breaker_open(&self, key: &ServerKey) -> bool {
        self.errors
            .get(key)
            .and_then(|s| s.opened)
            .is_some_and(|t| t.elapsed() < Duration::from_secs(CIRCUIT_BREAKER_COOLDOWN_SEC))
    }
}

crate::hermes_cli::config::readers! {
    Config {
        timeout,
        lifecycle,
    }
    Cfg {
        enabled => true,
        disabled => false,
        url,
        command,
        auth,
        headers,
        args,
        cwd,
        protocol,
        tools,
        trust,
        required => false,
        supports_parallel_tool_calls => false,
    }
}

pub const ORDERED_KEYED_SETS: &[&str] = &["connecting", "parallel_safe"];

pub const ORDERED_KEYED_LEDGERS: &[&str] = &[
    "servers",
    "scope_keys",
    "tool_scopes",
    "adopted_identities",
    "connect_errors",
    "lazy_configs",
    "lazy_fingerprints",
    "lazy_tool_names",
    "connect_retry_after",
    "connect_failures",
    "error_counts",
    "breaker_opened_at",
    "errors_all_application",
    "trust_levels",
    "tool_read_only_hints",
    "cost_policies",
];

pub const RECYCLED_RECONNECT_TIMEOUT: f64 = 15.0;
pub const PARKED_RETRY_INTERVAL: usize = 300;
pub const PARKED_PROBE_BACKOFF_MAX: usize = 3600;
pub const STDIO_RESPAWN_WAIT_SEC: f64 = 15.0;
pub const DEFAULT_KEEPALIVE_INTERVAL: usize = 180;
pub const MIN_KEEPALIVE_INTERVAL: usize = 5;
pub const MCP_LOOP_DRAIN_TIMEOUT: f64 = 3.0;
pub const MCP_DISCOVERY_PASS_MAX_SEC: usize = 300;
pub const MCP_DISCOVERY_LOCK_RETRY_DELAY_S: f64 = 0.5;
pub const BACKOFF_JITTER: f64 = 0.2;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        protocol || "auto",
    }
    Raw {
        exclude,
        include,
    }
}

crate::native::inputs::required! {
    Cfg {
        command,
        cwd,
        url,
    }
    Config {
        lifecycle,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        args,
        command,
        cwd,
        disabled => false,
        enabled => true,
        required => false,
        supports_parallel_tool_calls => false,
        tools,
        trust,
        url,
    }
    Config {
        lifecycle,
        timeout,
    }
    Updated {
        path ["PATH"] => "",
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_disabled remove ["disabled"] => null,
    }
    Entry {
        pop_disabled remove ["disabled"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_enabled ["enabled"],
    }
    Updated {
        set_path ["PATH"],
    }
}

crate::native::inputs::checks! {
    Cfg {
        has_command ["command"] truthy,
        has_url ["url"] truthy,
    }
}

crate::native::inputs::normalized! {
    Cfg {
        protocol_lower_strip ["protocol"] lower_trim true true => "auto",
    }
}
