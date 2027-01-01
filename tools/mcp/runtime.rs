//! Profile-local registry. Configuration reconciliation never creates a transport.
use super::{
    connection::MCPServerTask,
    models::{mcp_server_enabled, parse_boolish},
    schema::mcp_prefixed_tool_name,
    transport::{valid_name, Endpoint, Session, TransportFailure},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

pub fn connect_backoff(failures: u32) -> Duration {
    if failures == 0 {
        return Duration::ZERO;
    }
    Duration::from_secs((30u64 << ((failures - 1).min(5))).min(600))
}
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct ReconcileOutcome {
    pub removed: Vec<String>,
    pub added: Vec<String>,
    pub pending: Vec<String>,
}
pub(super) struct Entry<S> {
    pub config: Value,
    pub endpoint: Option<Endpoint>,
    pub session: Option<MCPServerTask<S>>,
    pub failures: u32,
    pub retry_after: Option<Instant>,
    pub failure: Option<TransportFailure>,
}
impl<S: Session> Entry<S> {
    fn parse(name: &str, cfg: &Value) -> Result<Self, &'static str> {
        if !valid_name(name) || !cfg.is_object() {
            return Err("invalid MCP server entry");
        }
        let endpoint = if mcp_server_enabled(cfg) {
            if let Some(raw) = cfg.get("tools") {
                if !raw.is_object() {
                    return Err("invalid tool filter");
                }
                for key in ["include", "exclude"] {
                    if let Some(v) = raw.get(key) {
                        if !(v.is_string()
                            || v.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
                        {
                            return Err("invalid tool filter");
                        }
                    }
                }
            }
            Some(Endpoint::parse(name, cfg)?)
        } else {
            None
        };
        Ok(Self {
            config: if endpoint.is_none() {
                json!({"enabled":false})
            } else {
                cfg.clone()
            },
            endpoint,
            session: None,
            failures: 0,
            retry_after: None,
            failure: None,
        })
    }
    pub fn ready(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.recycle_reason(Instant::now()).is_none())
    }
    pub fn parked(&self) -> bool {
        self.failures > 5
            || matches!(
                self.failure,
                Some(
                    TransportFailure::Authentication
                        | TransportFailure::Forbidden
                        | TransportFailure::Malformed
                        | TransportFailure::Protocol
                )
            )
    }
    pub fn awaiting(&self) -> bool {
        self.endpoint.is_some()
            && !self.ready()
            && !self.parked()
            && self.retry_after.is_none_or(|d| Instant::now() >= d)
    }
    pub fn clear_failure(&mut self) {
        self.failures = 0;
        self.retry_after = None;
        self.failure = None;
    }
    pub fn fail(&mut self, f: TransportFailure) {
        self.session = None;
        self.failure = Some(f);
        self.failures = self.failures.saturating_add(1);
        self.retry_after = Some(Instant::now() + connect_backoff(self.failures));
    }
    pub fn status(&self, name: &str) -> Value {
        let ready = self.ready();
        let status = if self.endpoint.is_none() {
            "disabled"
        } else if ready {
            "connected"
        } else if self.failure.is_some() {
            "failed"
        } else {
            "configured"
        };
        let mut result = json!({"name":name,"status":status,"disabled":self.endpoint.is_none(),"connected":ready,
            "transport":self.endpoint.as_ref().map(Endpoint::kind),
            "tools":self.session.as_ref().filter(|_|ready).map_or(0,|s|s.tools.len()),
            "needs_auth":matches!(self.failure,Some(TransportFailure::Authentication|TransportFailure::Forbidden)),
            "generation":self.session.as_ref().map(MCPServerTask::generation)});
        if let Some(f) = self.failure {
            result["error"] = json!(f.summary());
        }
        if let Some(reason) = self
            .session
            .as_ref()
            .and_then(|s| s.recycle_reason(Instant::now()))
        {
            result["recycle_reason"] = json!(reason)
        }
        result
    }
}

pub struct Runtime<S> {
    pub(super) entries: BTreeMap<String, Entry<S>>,
    generation: u64,
}
impl<S: Session> Default for Runtime<S> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            generation: 0,
        }
    }
}
impl<S: Session> Runtime<S> {
    pub(super) fn advance_generation(&mut self) -> Result<u64, &'static str> {
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("generation exhausted")?;
        Ok(self.generation)
    }
    pub fn reconcile_mcp_servers_with_config(
        &mut self,
        servers: &Value,
    ) -> Result<ReconcileOutcome, &'static str> {
        let parsed: Result<BTreeMap<String, Entry<S>>, &'static str> = (|| {
            let mut next = BTreeMap::new();
            let mut seen = BTreeSet::new();
            for (name, cfg) in servers.as_object().ok_or("expected an MCP server map")? {
                if !seen.insert(mcp_prefixed_tool_name(name, "probe").to_lowercase()) {
                    return Err("ambiguous MCP server name");
                }
                next.insert(name.clone(), Entry::<S>::parse(name, cfg)?);
            }
            Ok(next)
        })();
        let mut next = match parsed {
            Ok(v) => v,
            Err(e) => {
                self.entries.clear();
                return Err(e);
            }
        };
        let mut result = ReconcileOutcome::default();
        for (name, entry) in std::mem::take(&mut self.entries) {
            if next
                .get(&name)
                .is_some_and(|new| new.config == entry.config && new.endpoint == entry.endpoint)
            {
                next.insert(name, entry);
            } else if entry.endpoint.is_some() {
                result.removed.push(name)
            }
        }
        self.entries = next;
        result.added = self.awaiting_connect();
        Ok(result)
    }
    pub fn status(&self) -> Vec<Value> {
        self.entries
            .iter()
            .map(|(name, e)| e.status(name))
            .collect()
    }
    pub fn connected_names(&self) -> BTreeSet<String> {
        self.entries
            .iter()
            .filter(|(_, e)| e.ready())
            .map(|(name, _)| name.clone())
            .collect()
    }
    pub fn awaiting_connect(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(_, e)| e.awaiting())
            .map(|(name, _)| name.clone())
            .collect()
    }
    pub fn reload_outcome(&self) -> (Vec<String>, Vec<String>) {
        self.entries
            .iter()
            .filter(|(_, e)| e.endpoint.is_some())
            .map(|(name, _)| name.clone())
            .partition(|n| self.entries[n].ready())
    }
    pub fn lookup_tool(&self, name: &str) -> Option<(&str, &str)> {
        let mut found = None;
        for (server, e) in &self.entries {
            if !e.ready() {
                continue;
            }
            for raw in e.session.as_ref()?.tools.keys() {
                if mcp_prefixed_tool_name(server, raw) == name {
                    if found.is_some() {
                        return None;
                    }
                    found = Some((server.as_str(), raw.as_str()));
                }
            }
        }
        found
    }
    pub fn filter_mcp_tools_for_servers(
        &self,
        names: &[String],
        servers: &BTreeSet<String>,
    ) -> Vec<String> {
        names
            .iter()
            .filter(|t| {
                self.lookup_tool(t)
                    .is_some_and(|(s, _)| servers.contains(s))
            })
            .cloned()
            .collect()
    }
    pub fn is_mcp_tool_parallel_safe(&self, name: &str) -> bool {
        self.lookup_tool(name).is_some_and(|(s, _)| {
            parse_boolish(
                &self.entries[s].config["supports_parallel_tool_calls"],
                false,
            )
        })
    }
    pub fn shutdown(&mut self, names: Option<&BTreeSet<String>>) {
        for (name, e) in &mut self.entries {
            if names.is_none_or(|names| names.contains(name)) {
                e.session = None;
                e.clear_failure();
            }
        }
    }
    pub fn recycle_idle(&mut self) -> Vec<String> {
        let mut closed = vec![];
        for (name, e) in &mut self.entries {
            if e.session.is_some() && !e.ready() {
                e.session = None;
                closed.push(name.clone())
            }
        }
        closed
    }
}

crate::hermes_cli::config::readers! {
    NewCfg {
        supports_parallel_tool_calls => false,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        exception,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ParkReason {
        permanent ["permanent"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    NewCfg {
        supports_parallel_tool_calls => false,
    }
}
