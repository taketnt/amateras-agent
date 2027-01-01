use super::fixture::*;
pub use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_contract::AuthorityRefusal,
        session_controls::{AuthorityConnection, ControlResult},
        session_local_mcp::{fingerprint, session_scope, PrivateServers},
        session_mutations::{branch_session, BranchOwner, BranchSelection},
    },
    persistence::{
        authority::{runtime::SessionRuntimeRepository, vocabulary::OwnerRule},
        sqlite::authority::runtime::{RuntimeOwnership, SQLiteSessionRuntimeRepository},
    },
    tui_gateway::{
        contracts::base::PROTOCOL,
        method_ctx::{Handler, WithBranches},
        session_transports::Transport,
    },
};
use std::cell::Cell;
struct Guard;
impl RuntimeOwnership for Guard {
    fn assert_profile_owner(&self) -> Result<(), PersistenceError> {
        Ok(())
    }
    fn same_history_owner(&self, a: &str, b: &str, _: Option<&OwnerRule>) -> bool {
        a == b
    }
}
pub fn store(db: Connection) -> SQLiteSessionRuntimeRepository {
    SQLiteSessionRuntimeRepository::new(db, Box::new(Guard)).unwrap()
}
pub fn actor(caps: &[&str]) -> AuthorityConnection {
    let caps: Vec<_> = caps.iter().map(|s| format!("session:{s}")).collect();
    let mut a = AuthorityConnection::new(
        "work",
        "inst",
        &json!({"user_id":"owner","capabilities":caps}),
        false,
    )
    .unwrap();
    if a.allows("session:read") {
        a.attach(&root(), 0, |_, _, _| true).unwrap();
    }
    a
}
pub fn params(payload: Value) -> Value {
    json!({"session_id":root(),"operation":"branch","request_id":"copy","expected_revision":0,"expected_generation":0,"payload":payload})
}
#[derive(Default)]
pub struct Host {
    pub checks: Cell<usize>,
    pub deny_at: Option<usize>,
    pub revoked: bool,
    pub selected: Cell<usize>,
    pub borrowed: Option<Value>,
    pub connected: Vec<usize>,
    pub events: Vec<Value>,
    pub installed: Option<Value>,
    pub fail: Option<&'static str>,
    pub during: Option<Box<dyn Fn()>>,
}
impl Handler for Host {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        !self.revoked && sid == root()
    }
    fn call(&mut self, _: &AuthorityConnection, m: &str, _: &Value) -> ControlResult {
        if m == "session.resume" {
            return Ok(
                json!({"session_id":root(),"stored_session_id":root(),"messages":[],"message_count":0,"running":false,"authority_epoch":4,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":0,"execution_generation":0,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
            );
        }
        Err(AuthorityRefusal::new("host_fallback"))
    }
}
impl BranchOwner for Host {
    fn authorize_branch(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.checks.set(self.checks.get() + 1);
        if self.deny_at == Some(self.checks.get()) || !self.owns(a, s) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn borrowed_servers(&self, scope: &str) -> ControlResult<Value> {
        assert_eq!(scope, session_scope("work", &root()));
        self.borrowed
            .clone()
            .ok_or_else(|| AuthorityRefusal::new("missing"))
    }
    fn select_branch(&self, child: &str, _: &PrivateServers) -> ControlResult<BranchSelection> {
        assert_ne!(child, root());
        self.selected.set(self.selected.get() + 1);
        if let Some(f) = &self.during {
            f()
        }
        if let Some(reason) = self.fail {
            return Err(AuthorityRefusal::new(reason));
        }
        Ok(BranchSelection {
            connected: self.connected.iter().copied().collect(),
            schemas: vec![json!({"name":"demo"})],
            config_secret_ref: Some("child-reference".into()),
        })
    }
    fn branch_committed(&mut self, s: &str, r: &Value, servers: Option<PrivateServers>) {
        assert_eq!(s, root());
        self.events.push(r.clone());
        self.installed = servers.map(|v| v.transports().clone())
    }
}
pub fn direct(db: &dyn SessionRuntimeRepository, h: &mut Host, p: &Value) -> ControlResult {
    branch_session(db, 4, "work", &actor(&["read", "create", "control"]), p, h)
}
pub fn link() -> Transport {
    let grant = Grant {
        subject: "owner".into(),
        profile_id: "work".into(),
        instance_id: "inst".into(),
        purpose: "interactive".into(),
        scope: "profile".into(),
        via: None,
        refuse_restart_wait: false,
        capabilities: ["read", "control", "submit", "create", "approve", "respond"]
            .iter()
            .map(|c| format!("session:{c}"))
            .collect(),
    };
    Transport::new(grant, "epoch", 4, json!({"sources":[],"parameters":[]})).unwrap()
}
pub fn rpc(t: &mut Transport, h: &mut impl Handler, m: &str, p: Value) -> Value {
    let request = json!({"jsonrpc":"2.0","id":8,"method":m,"params":p});
    let r = t.receive(h, &request.to_string(), 0).unwrap();
    assert_eq!(r["id"], 8);
    r
}
