use amateras_agent::{
    hermes_cli::{
        mcp_config::{ConfigHost, ProbeFailure},
        web_routers::mcp::{ServerFactory, ServerHost},
        web_server_mcp::ServerSnapshot,
    },
    tools::mcp::models::canonical_digest,
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
pub const URL: &str = "https://demo.example/mcp";
#[derive(Default)]
pub struct Data {
    pub user: RefCell<Value>,
    pub portable: RefCell<Value>,
    pub owners: RefCell<Value>,
    pub deny: Cell<&'static str>,
    pub managed: Cell<&'static str>,
    pub conflict: Cell<bool>,
    pub saved: Cell<usize>,
    pub probes: Cell<usize>,
    pub tokens: Cell<bool>,
    pub key: Cell<bool>,
    pub failure: Cell<Option<ProbeFailure>>,
    pub cached: Cell<bool>,
    pub unavailable: Cell<bool>,
}
impl Data {
    pub fn new(user: Value) -> Rc<Self> {
        Rc::new(Self {
            user: user.into(),
            portable: json!({}).into(),
            owners: json!({}).into(),
            managed: Cell::new("unmanaged"),
            ..Self::default()
        })
    }
    pub fn example() -> Rc<Self> {
        Self::new(json!({"mcp_servers":{"demo":{"url":URL}},"other":"keep"}))
    }
    pub fn plugin(&self) {
        self.portable.replace(json!({"portable":{"url":URL}}));
        self.owners.replace(json!({"portable":"extension"}));
    }
}
pub struct Factory(pub Rc<Data>);
impl ServerFactory for Factory {
    type Handle = Handle;
    fn open(&self) -> Result<Self::Handle, u16> {
        Ok(Handle(self.0.clone()))
    }
}
pub struct Handle(pub Rc<Data>);
impl ServerHost for Handle {
    fn snapshot(&self) -> Result<ServerSnapshot, u16> {
        if self.0.unavailable.get() {
            return Err(503);
        }
        Ok(ServerSnapshot {
            config: self.0.user.borrow().clone(),
            portable: self.0.portable.borrow().clone(),
            owners: self.0.owners.borrow().clone(),
            descriptions: json!({"portable":"Example plugin"}),
        })
    }
    fn has_local_key(&self, key: &str, url: &str) -> bool {
        self.0.key.get() && key == "MCP_DEMO_API_KEY" && url == URL
    }
}
impl ConfigHost for Handle {
    fn authorized(&self, action: &str, name: &str, fp: &str) -> bool {
        assert!(!fp.is_empty());
        let deny = self.0.deny.get();
        deny != action && (deny.is_empty() || deny != name)
    }
    fn managed(&self, key: &str) -> bool {
        self.0.managed.get() == key
    }
    fn atomic_replace(&mut self, expected: &str, next: &Value) -> bool {
        if self.0.conflict.get() || expected != canonical_digest(&self.0.user.borrow()) {
            return false;
        }
        self.0.user.replace(next.clone());
        self.0.saved.set(self.0.saved.get() + 1);
        true
    }
    fn oauth_saved(&self, _: &str, _: &str) -> bool {
        self.0.tokens.get()
    }
    fn sign_out(&mut self, _: &str, _: &str) -> bool {
        self.0.tokens.replace(false)
    }
    fn cached_tools(&self, _: &str, _: &str) -> Option<Value> {
        self.0
            .cached
            .get()
            .then(|| json!({"tools":[{"name":"cached"}]}))
    }
    fn tool_visible(&self, _: &str, tool: &str) -> bool {
        tool != "hidden"
    }
    fn probe(&mut self, _: &str, _: &str, _: f64) -> Result<Value, ProbeFailure> {
        self.0.probes.set(self.0.probes.get() + 1);
        if let Some(f) = self.0.failure.get() {
            return Err(f);
        }
        Ok(
            json!({"tools":[{"name":"visible","schema_chars":14,"input":"private"},{"name":"hidden"},{"name":"bad name"}],"prompts":4,"resources":2}),
        )
    }
}
