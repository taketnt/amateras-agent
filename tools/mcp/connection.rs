//! One exclusively borrowed session per endpoint. A generation ends when its channel is dropped.
use super::{
    models::ToolFilterPolicy,
    schema::mcp_prefixed_tool_name,
    transport::{valid_name, Endpoint, Session, TransportFailure as Failure, TransportResult},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
pub const LATEST_HANDSHAKE_VERSION: &str = "2025-03-26";
pub const MCP_LIST_MAX_PAGES: usize = 50;
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
pub const KEEPALIVE_RPC_TIMEOUT: Duration = Duration::from_secs(30);

pub struct MCPServerTask<S> {
    channel: S,
    generation: u64,
    request_id: u64,
    started: Instant,
    last_tool: Instant,
    max_lifetime: Option<Duration>,
    idle_timeout: Option<Duration>,
    has_tools: bool,
    pub(super) tools: BTreeMap<String, Value>,
    pub(super) cache_meta: Value,
}
fn lifecycle(cfg: &Value, key: &str) -> Option<Duration> {
    let v = cfg.get(key).or_else(|| cfg.get("lifecycle")?.get(key))?;
    let n = v.as_f64().or_else(|| v.as_str()?.parse().ok())?;
    Duration::try_from_secs_f64(n).ok().filter(|v| !v.is_zero())
}
fn remaining(start: Instant, limit: Duration) -> TransportResult<Duration> {
    limit
        .checked_sub(start.elapsed())
        .filter(|v| !v.is_zero())
        .ok_or(Failure::Timeout)
}
impl<S: Session> MCPServerTask<S> {
    pub(super) fn start(
        channel: S,
        generation: u64,
        endpoint: &Endpoint,
        cfg: &Value,
        started: Instant,
    ) -> TransportResult<Self> {
        let stdio = matches!(endpoint, Endpoint::Stdio { .. });
        let mut this = Self {
            channel,
            generation,
            request_id: 0,
            started,
            last_tool: started,
            max_lifetime: if stdio {
                lifecycle(cfg, "max_lifetime_seconds")
            } else {
                None
            },
            idle_timeout: if stdio {
                lifecycle(cfg, "idle_timeout_seconds")
            } else {
                None
            },
            has_tools: false,
            tools: BTreeMap::new(),
            cache_meta: Value::Null,
        };
        let mode = cfg["protocol"].as_str().unwrap_or("auto");
        let modern = matches!(mode, "modern" | "stateless" | "2026-07-28");
        let result = if modern {
            this.rpc(
                "server/discover",
                &json!({}),
                remaining(started, CONNECT_TIMEOUT)?,
            )?
        } else {
            let init = json!({"protocolVersion":LATEST_HANDSHAKE_VERSION,"capabilities":{},"clientInfo":{"name":"amateras-agent","version":env!("CARGO_PKG_VERSION")}});
            let result = this.rpc("initialize", &init, remaining(started, CONNECT_TIMEOUT)?)?;
            if !matches!(
                result["protocolVersion"].as_str(),
                Some("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")
            ) || !result["capabilities"].is_object()
            {
                return Err(Failure::Protocol);
            }
            this.channel.notify(
                &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                remaining(started, CONNECT_TIMEOUT)?,
            )?;
            result
        };
        remaining(started, CONNECT_TIMEOUT)?;
        if !result.is_object() {
            return Err(Failure::Malformed);
        }
        this.has_tools =
            result["capabilities"].is_null() || result["capabilities"]["tools"].is_object();
        this.last_tool = Instant::now();
        Ok(this)
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn recycle_reason(&self, now: Instant) -> Option<&'static str> {
        if self
            .max_lifetime
            .is_some_and(|d| now.saturating_duration_since(self.started) >= d)
        {
            Some("max_lifetime_seconds")
        } else if self
            .idle_timeout
            .is_some_and(|d| now.saturating_duration_since(self.last_tool) >= d)
        {
            Some("idle_timeout_seconds")
        } else {
            None
        }
    }
    pub(super) fn rpc(
        &mut self,
        method: &str,
        params: &Value,
        limit: Duration,
    ) -> TransportResult<Value> {
        if limit.is_zero() || self.recycle_reason(Instant::now()).is_some() {
            return Err(Failure::Closed);
        }
        self.request_id = self.request_id.checked_add(1).ok_or(Failure::Closed)?;
        let req = json!({"jsonrpc":"2.0","id":self.request_id,"method":method,"params":params});
        let started = Instant::now();
        let reply = self.channel.exchange(&req, limit)?;
        if method == "tools/call" {
            self.last_tool = Instant::now();
        }
        remaining(started, limit)?;
        if reply["jsonrpc"] != "2.0" || reply["id"] != self.request_id {
            return Err(Failure::Malformed);
        }
        if let Some(err) = reply.get("error") {
            return Err(match err["code"].as_i64() {
                Some(401) => Failure::Authentication,
                Some(403) => Failure::Forbidden,
                _ => Failure::Protocol,
            });
        }
        let result = reply
            .get("result")
            .filter(|v| v.is_object())
            .ok_or(Failure::Malformed)?;
        Ok(result.clone())
    }
    pub(super) fn list_all_tools(
        &mut self,
        name: &str,
        cfg: &Value,
    ) -> TransportResult<BTreeMap<String, Value>> {
        let filter = ToolFilterPolicy::from_raw(&cfg["tools"]);
        let mut out = BTreeMap::new();
        if !self.has_tools {
            return Ok(out);
        }
        let mut seen = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut params = json!({});
        let mut cache = json!({});
        let started = Instant::now();
        for index in 0..MCP_LIST_MAX_PAGES {
            let page = self.rpc("tools/list", &params, remaining(started, CONNECT_TIMEOUT)?)?;
            if index == 0 {
                for (snake, camel) in [("ttl_ms", "ttlMs"), ("cache_scope", "cacheScope")] {
                    if let Some(v) = page.get(snake).or_else(|| page.get(camel)) {
                        cache[snake] = v.clone();
                    }
                }
            }
            for item in page["tools"].as_array().ok_or(Failure::Malformed)? {
                let raw = item["name"]
                    .as_str()
                    .filter(|n| valid_name(n))
                    .ok_or(Failure::Malformed)?;
                if !filter.allows(raw) {
                    continue;
                }
                if !names.insert(mcp_prefixed_tool_name(name, raw)) || out.len() >= 10000 {
                    return Err(Failure::Malformed);
                }
                out.insert(raw.to_string(), item.clone());
            }
            match page.get("nextCursor").or_else(|| page.get("next_cursor")) {
                None | Some(Value::Null) => {
                    self.cache_meta = cache;
                    return Ok(out);
                }
                Some(Value::String(cursor)) if cursor.is_empty() => {
                    self.cache_meta = cache;
                    return Ok(out);
                }
                Some(Value::String(cursor))
                    if cursor.len() <= 4096 && seen.insert(cursor.clone()) =>
                {
                    params = json!({"cursor":cursor});
                }
                _ => return Err(Failure::Malformed),
            }
        }
        Err(Failure::Protocol)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        client_cert,
        client_key,
        auth,
        single_instance,
        sampling => {},
        elicitation => {},
        url,
        transport,
        skip_preflight,
        headers,
        ssl_verify => true,
        strict_redirect_headers,
        oauth,
        identity_header,
        command,
        args => [],
        protocol => "auto",
    }
    SamplingConfig {
        enabled => true,
    }
    ElicitationConfig {
        enabled => true,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RetryBudget {
        initial_retries: i64 => 0,
        backoff: f64 => 1.0,
    }
}

pub const ORDERED_MCP_TYPE_EXPORTS: &[&str] = &[
    "CreateMessageResult",
    "CreateMessageResultWithTools",
    "ErrorData",
    "SamplingCapability",
    "SamplingToolsCapability",
    "TextContent",
    "ToolUseContent",
    "ElicitRequestParams",
    "ElicitResult",
    "ServerNotification",
    "ToolListChangedNotification",
    "PromptListChangedNotification",
    "ResourceListChangedNotification",
];

pub const OSV_MALWARE_CHECK_TIMEOUT_S: f64 = 5.0;

crate::native::inputs::required! {
    Config {
        url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        command ["command"],
        url ["url"],
    }
    Fresh {
        url ["url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        args => [],
        client_cert,
        client_key,
        command,
        elicitation => {},
        protocol => "auto",
        sampling => {},
        single_instance,
        skip_preflight,
        ssl_verify => true,
        transport,
        url,
    }
    ElicitationConfig {
        enabled => true,
    }
    Fresh {
        url,
    }
    SamplingConfig {
        enabled => true,
    }
}

crate::native::inputs::checks! {
    Config {
        has_single_instance ["single_instance"] truthy,
        transport_is_not_sse ["transport"] ne => "sse",
        transport_is_sse ["transport"] eq => "sse",
    }
}

crate::native::inputs::normalized! {
    Config {
        protocol_lower_strip ["protocol"] lower_trim true false => "auto",
    }
}
