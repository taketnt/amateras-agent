use super::{
    client::{link, rpc, AuthorityConnection, Host},
    fixture::{json, Value},
};
use amateras_agent::{
    hermes_cli::{
        mcp_config::{ConfigHost, ProbeFailure},
        web_routers::mcp::ServerHost,
        web_server_mcp::ServerSnapshot,
    },
    tools::mcp::models::canonical_digest,
    tui_gateway::{
        mcp_rpc_helpers::RuntimeState,
        methods_tools::{McpOwner, McpSecret, WithMcpServers},
    },
};
use std::cell::Cell;

pub const URL: &str = "https://demo.example/mcp";
#[derive(Default)]
pub struct Owner {
    pub sessions: Option<amateras_agent::tui_gateway::mcp_oauth_sessions::Sessions>,
    pub user: Value,
    pub plugin: bool,
    pub mode: &'static str,
    pub checks: Cell<usize>,
    pub reads: Cell<usize>,
    pub states: Cell<usize>,
    pub probes: usize,
    pub writes: usize,
    pub secret: Option<(String, String)>,
}
impl Owner {
    pub fn new() -> Self {
        Self {
            user: json!({"other":"preserved","mcp_servers":{"demo":{"url":URL}}}),
            ..Self::default()
        }
    }
    pub fn request(&mut self, method: &str, p: Value) -> Value {
        let mut host = Host::default();
        let mut h = WithMcpServers {
            host: &mut host,
            owner: self,
        };
        let result = rpc(&mut link(), &mut h, method, p);
        assert!(!result.to_string().contains("PRIVATE"), "{method}");
        result
    }
    pub fn ok(&mut self, method: &str, p: Value) -> Value {
        let r = self.request(method, p);
        assert!(r.get("result").is_some(), "{method}: {r}");
        r["result"].clone()
    }
    pub fn error(&mut self, method: &str, p: Value, code: i32) {
        let r = self.request(method, p);
        assert_eq!(r["error"]["code"], code, "{method}: {r}");
        assert_eq!(self.writes, 0);
        assert!(self.secret.is_none());
    }
}
impl ServerHost for Owner {
    fn snapshot(&self) -> Result<ServerSnapshot, u16> {
        self.reads.set(self.reads.get() + 1);
        if self.mode == "offline" {
            return Err(503);
        }
        let mut s = ServerSnapshot::from_config(self.user.clone());
        if self.plugin {
            s.portable = json!({"portable":{"url":URL}});
            s.owners = json!({"portable":"extension"});
            s.descriptions = json!({"portable":"Plugin server","demo":"PRIVATE"});
        }
        Ok(s)
    }
    fn has_local_key(&self, key: &str, url: &str) -> bool {
        self.mode == "local" && key == "MCP_NEW_API_KEY" && url == URL
    }
}
fn tools(name: &str) -> Value {
    json!({"tools":[{"name":name,"schema_chars":24,"description":"PRIVATE"},{"name":"hidden"},{"name":"skip"}],
        "prompts":2,"resources":3,"raw":"PRIVATE"})
}
impl ConfigHost for Owner {
    fn authorized(&self, action: &str, _: &str, digest: &str) -> bool {
        assert_eq!(digest.len(), 64);
        self.mode != action
    }
    fn managed(&self, key: &str) -> bool {
        self.mode == "managed" && key == "mcp_servers.demo"
            || self.mode == "locked" && key.is_empty()
    }
    fn atomic_replace(&mut self, expected: &str, next: &Value) -> bool {
        assert_eq!(expected, canonical_digest(&self.user));
        assert!(!next.to_string().contains("PRIVATE"));
        if self.mode == "race" {
            return false;
        }
        self.user = next.clone();
        self.writes += 1;
        true
    }
    fn oauth_saved(&self, _: &str, url: &str) -> bool {
        self.mode == "token" && url == URL
    }
    fn cached_tools(&self, _: &str, _: &str) -> Option<Value> {
        (self.mode == "cached").then(|| tools("cached"))
    }
    fn tool_visible(&self, _: &str, name: &str) -> bool {
        name != "hidden"
    }
    fn probe(&mut self, _: &str, _: &str, _: f64) -> Result<Value, ProbeFailure> {
        self.probes += 1;
        match self.mode {
            "timeout" => Err(ProbeFailure::Timeout),
            "bad" => Ok(json!({"tools":"PRIVATE"})),
            _ => Ok(tools("fresh")),
        }
    }
}
impl McpOwner for Owner {
    fn oauth_sessions(
        &mut self,
    ) -> Option<&mut amateras_agent::tui_gateway::mcp_oauth_sessions::Sessions> {
        self.sessions.as_mut()
    }
    fn generation(&self, a: &AuthorityConnection) -> Option<u64> {
        assert!(matches!(a.profile(), "work" | "other"));
        let n = self.checks.get() + 1;
        self.checks.set(n);
        match self.mode {
            "revoked" => None,
            "new_generation" => Some(2),
            "changed" if n >= 3 => Some(2),
            "during" if n >= 4 => None,
            _ => Some(1),
        }
    }
    fn runtime_state(&self, name: &str, digest: &str) -> RuntimeState {
        self.states.set(self.states.get() + 1);
        assert_eq!(digest, canonical_digest(&self.user["mcp_servers"][name]));
        match name {
            "live" => RuntimeState::Connected(9),
            "busy" => RuntimeState::Connecting,
            "failed" => RuntimeState::Failed { needs_auth: true },
            "lazy" => RuntimeState::Lazy,
            _ => RuntimeState::Configured,
        }
    }
    fn preset(&self, key: &str) -> Option<Value> {
        (key == "demo").then(|| json!({"url":URL}))
    }
    fn save_with_secret(
        &mut self,
        _: &str,
        expected: &str,
        next: &Value,
        key: McpSecret<'_>,
    ) -> bool {
        if self.mode == "no_secret"
            || !key.variable.starts_with("MCP_")
            || !self.atomic_replace(expected, next)
        {
            return false;
        }
        self.secret = Some((key.variable.into(), key.value.into()));
        true
    }
}
