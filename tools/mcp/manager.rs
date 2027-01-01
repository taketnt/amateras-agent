//! Profile-scoped MCP manager. All I/O is explicit, serialized and authorized.
use super::{
    call_failures::{CallFailure, FailureKind},
    connection::{MCPServerTask, CONNECT_TIMEOUT, KEEPALIVE_RPC_TIMEOUT},
    handlers,
    models::resolve_tool_timeout,
    policy::McpPolicy,
    runtime::{Entry, ReconcileOutcome, Runtime},
    schema::mcp_prefixed_tool_name,
    transport::{sensitive_arguments, Endpoint, TransportFailure, TransportHost},
};
use crate::approval::context::ApprovalContext;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub struct MCPManager<H: TransportHost> {
    home: PathBuf,
    host: H,
    runtime: Runtime<H::Channel>,
}

pub fn discovery_connect_concurrency(config: &Value) -> usize {
    config["mcp"]["discovery_concurrency"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(4)
}
fn call_failure(f: TransportFailure) -> CallFailure {
    use TransportFailure::*;
    let kind = match f {
        NotDispatched => FailureKind::NotDispatched,
        Timeout => FailureKind::Timeout,
        Closed => FailureKind::Closed,
        Cancelled => FailureKind::Cancelled,
        Malformed => FailureKind::Parse,
        Authentication | Forbidden | Protocol => FailureKind::Protocol,
        Transport | Unavailable => FailureKind::Transport,
    };
    let failure = CallFailure::new(kind, f.summary());
    match f {
        Authentication => failure.with_status(401),
        Forbidden => failure.with_status(403),
        _ => failure,
    }
}

impl<H: TransportHost> MCPManager<H> {
    pub fn new(home: &Path, host: H) -> Self {
        Self {
            home: home.to_owned(),
            host,
            runtime: Runtime::default(),
        }
    }
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn register_mcp_servers(
        &mut self,
        servers: &Value,
    ) -> Result<ReconcileOutcome, &'static str> {
        self.runtime.reconcile_mcp_servers_with_config(servers)
    }
    pub fn status(&self) -> Vec<Value> {
        self.runtime.status()
    }
    pub fn connected_names(&self) -> BTreeSet<String> {
        self.runtime.connected_names()
    }
    pub fn mcp_servers_awaiting_connect(&self) -> Vec<String> {
        self.runtime.awaiting_connect()
    }
    pub fn mcp_reload_outcome(&self) -> (Vec<String>, Vec<String>) {
        self.runtime.reload_outcome()
    }
    pub fn is_mcp_tool_parallel_safe(&self, name: &str) -> bool {
        self.runtime.is_mcp_tool_parallel_safe(name)
    }
    pub fn shutdown(&mut self, names: Option<&BTreeSet<String>>) {
        self.runtime.shutdown(names)
    }
    pub fn recycle_idle(&mut self) -> Vec<String> {
        self.runtime.recycle_idle()
    }
    /// Reset the retry gate only. A subsequent explicit connect still requires authorization.
    pub fn retry_connections_now(&mut self, names: &BTreeSet<String>) {
        for name in names {
            if let Some(entry) = self.runtime.entries.get_mut(name) {
                entry.clear_failure()
            }
        }
    }
    fn bound(&self, policy: &McpPolicy) -> Result<&Entry<H::Channel>, String> {
        let entry = self
            .runtime
            .entries
            .get(policy.server())
            .ok_or("unknown MCP server")?;
        if entry.endpoint.is_none() || !policy.matches_config(&entry.config) {
            return Err("MCP configuration or policy changed".into());
        }
        Ok(entry)
    }
    pub fn connect(
        &mut self,
        policy: &mut McpPolicy,
        ctx: &ApprovalContext,
    ) -> Result<u64, String> {
        let server = policy.server().to_owned();
        let entry = self.bound(policy)?;
        if entry.ready() {
            return Ok(entry
                .session
                .as_ref()
                .ok_or("missing session")?
                .generation());
        }
        if !entry.awaiting() {
            return Err("MCP server is parked or in cooldown".into());
        }
        let endpoint = entry.endpoint.as_ref().ok_or("server disabled")?.clone();
        let details = match &endpoint {
            Endpoint::Http { url, .. } => {
                json!({"server":server,"transport":endpoint.kind(),"url":url})
            }
            Endpoint::Stdio { command, args } => {
                json!({"server":server,"transport":"stdio","command":command,"args":args})
            }
        };
        policy.authorize_utility(ctx, "connect", &details)?;
        let generation = self.runtime.advance_generation()?;
        let entry = self
            .runtime
            .entries
            .get_mut(&server)
            .ok_or("unknown server")?;
        entry.session = None;
        let started = Instant::now();
        let result = self
            .host
            .open(&self.home, &server, &endpoint, CONNECT_TIMEOUT)
            .and_then(|channel| {
                MCPServerTask::start(channel, generation, &endpoint, &entry.config, started)
            });
        match result {
            Ok(session) => {
                entry.session = Some(session);
                entry.clear_failure();
                Ok(generation)
            }
            Err(e) => {
                entry.fail(e);
                Err(e.summary().into())
            }
        }
    }
    pub fn reconnect(
        &mut self,
        policy: &mut McpPolicy,
        ctx: &ApprovalContext,
    ) -> Result<u64, String> {
        self.bound(policy)?;
        let names = BTreeSet::from([policy.server().to_owned()]);
        self.shutdown(Some(&names));
        self.connect(policy, ctx)
    }
    pub fn ping(&mut self, policy: &mut McpPolicy, ctx: &ApprovalContext) -> Result<(), String> {
        if !self.bound(policy)?.ready() {
            return Err("MCP server not connected".into());
        }
        policy.authorize_utility(ctx, "ping", &json!({}))?;
        let entry = self
            .runtime
            .entries
            .get_mut(policy.server())
            .ok_or("unknown server")?;
        match entry.session.as_mut().ok_or("missing session")?.rpc(
            "ping",
            &json!({}),
            KEEPALIVE_RPC_TIMEOUT,
        ) {
            Ok(_) => Ok(()),
            Err(f) => {
                entry.fail(f);
                Err(f.summary().into())
            }
        }
    }
    /// Refresh an already connected session. Failed refresh cannot leave stale tools callable.
    pub fn discover(
        &mut self,
        policy: &mut McpPolicy,
        ctx: &ApprovalContext,
    ) -> Result<Vec<String>, String> {
        let server = policy.server().to_owned();
        if !self.bound(policy)?.ready() {
            return Err("connect explicitly before discovery".into());
        }
        policy.authorize_utility(ctx, "list_tools", &json!({}))?;
        let tools = {
            let entry = self
                .runtime
                .entries
                .get_mut(&server)
                .ok_or("unknown server")?;
            let session = entry.session.as_mut().ok_or("missing session")?;
            session.tools.clear();
            match session.list_all_tools(&server, &entry.config) {
                Ok(tools) => tools,
                Err(e) => {
                    entry.fail(e);
                    return Err(e.summary().into());
                }
            }
        };
        let names: Vec<_> = tools.keys().cloned().collect();
        let prefixed: Vec<_> = names
            .iter()
            .map(|raw| mcp_prefixed_tool_name(&server, raw))
            .collect();
        if prefixed
            .iter()
            .any(|n| self.runtime.lookup_tool(n).is_some())
        {
            return Err("ambiguous MCP tool name".into());
        }
        policy.register_tools(&names)?;
        self.runtime
            .entries
            .get_mut(&server)
            .and_then(|e| e.session.as_mut())
            .ok_or("missing session")?
            .tools = tools;
        Ok(prefixed)
    }
    pub fn registered_tools(&self) -> Vec<(String, Value)> {
        let mut result = Vec::new();
        for (server, entry) in &self.runtime.entries {
            if !entry.ready() {
                continue;
            }
            if let Some(task) = &entry.session {
                for (name, raw) in &task.tools {
                    result.push((mcp_prefixed_tool_name(server, name), raw.clone()));
                }
            }
        }
        result
    }
    pub fn call_tool(
        &mut self,
        policy: &mut McpPolicy,
        ctx: &ApprovalContext,
        tool: &str,
        args: &Value,
    ) -> Result<Value, String> {
        self.call_tool_until(policy, ctx, tool, args, None)
    }

    pub fn call_tool_until(
        &mut self,
        policy: &mut McpPolicy,
        ctx: &ApprovalContext,
        tool: &str,
        args: &Value,
        deadline: Option<Instant>,
    ) -> Result<Value, String> {
        let entry = self.bound(policy)?;
        if !entry.ready() {
            return Err("MCP server not connected".into());
        }
        if !args.is_object() || sensitive_arguments(args) {
            return Err("invalid or sensitive MCP arguments".into());
        }
        let server = policy.server().to_owned();
        let tools = &entry.session.as_ref().ok_or("missing session")?.tools;
        let raw = match self.runtime.lookup_tool(tool) {
            Some((owner, raw))
                if owner == server.as_str() && (!tools.contains_key(tool) || raw == tool) =>
            {
                raw.to_owned()
            }
            None if tools.contains_key(tool) => tool.to_owned(),
            _ => return Err("unknown or ambiguous MCP tool".into()),
        };
        let read_only = tools
            .get(&raw)
            .is_some_and(|v| v["annotations"]["readOnlyHint"] == true);
        let timeout = Duration::try_from_secs_f64(resolve_tool_timeout(&entry.config))
            .map_err(|_| "invalid timeout")?;
        policy.register_tools(&tools.keys().cloned().collect::<Vec<_>>())?;
        let entry = self
            .runtime
            .entries
            .get_mut(&server)
            .ok_or("unknown server")?;
        let session = entry.session.as_mut().ok_or("missing session")?;
        let mut failure = None;
        let result = handlers::call_tool(policy, ctx, &raw, args, read_only, |method, params| {
            if failure.is_some()
                || method != "tools/call"
                || params.get("name").and_then(Value::as_str) != Some(raw.as_str())
                || params.get("arguments") != Some(args)
            {
                return Err(call_failure(TransportFailure::Forbidden));
            }
            let wire = json!({"name":raw,"arguments":args});
            // Recompute after approval, including any time spent waiting for the operator.
            let timeout = match deadline {
                Some(end) => {
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(call_failure(TransportFailure::NotDispatched));
                    }
                    timeout.min(left)
                }
                None => timeout,
            };
            session.rpc(method, &wire, timeout).map_err(|f| {
                if !matches!(
                    f,
                    TransportFailure::NotDispatched
                        | TransportFailure::Cancelled
                        | TransportFailure::Protocol
                ) {
                    failure = Some(f)
                }
                call_failure(f)
            })
        });
        if let Some(f) = failure {
            entry.fail(f);
        }
        result
    }
}

crate::hermes_cli::config::readers! {
    Config {
        lazy => false,
    }
    SrvCfg {
        supports_parallel_tool_calls => false,
    }
    Cfg {
        args => [],
        command,
        transport => "http",
    }
}

pub const HYDRATE_RETRY_INTERVAL_SEC: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        error,
    }
}

crate::native::inputs::required! {
    Cfg {
        command,
    }
    Lazy {
        lazy_servers,
    }
    Parsed {
        error,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        url ["url"],
    }
    Config {
        url ["url"],
    }
    ParkReason {
        permanent ["permanent"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        args => [],
        command,
        transport => "http",
    }
    Config {
        lazy => false,
    }
    Lazy {
        lazy_servers,
    }
    SrvCfg {
        supports_parallel_tool_calls => false,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_connected ["connected"] => true,
        set_error ["error"],
        set_sampling ["sampling"],
        set_tools ["tools"],
    }
}

crate::native::inputs::checks! {
    Lazy {
        has_lazy_servers ["lazy_servers"] truthy,
    }
}
