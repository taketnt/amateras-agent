use super::{
    client::{actor, link, rpc, AuthorityConnection, Host},
    fixture::{json, root, Value},
};
pub use amateras_agent::{
    tools::connectors::{
        contract::{Actor, SettleReason, TargetState},
        live::Handle,
        operation::{ConnectionOperation, Target},
    },
    tui_gateway::{
        connector_refusals::Failure,
        methods_connectors::{Cards, ConnectionHost, Permission, Signal, WithConnections},
    },
};
use std::cell::Cell;
pub const LIST: &str = "connectors.list";
pub const CONNECT: &str = "connectors.connect";
pub const STATUS: &str = "connectors.operation.status";
pub const WAKE: &str = "connectors.operation.wake";
pub const RESPOND: &str = "connection.respond";
pub struct Backend {
    pub permission: Permission,
    pub checks: Cell<usize>,
    pub revoke_at: usize,
    pub now: f64,
    pub ids: usize,
    pub rows: Result<Vec<Value>, Failure>,
    pub events: Vec<(Signal, Handle, Value)>,
    pub reads: Cell<usize>,
}
impl ConnectionHost for Backend {
    fn permission(&self, _: &AuthorityConnection, s: Option<&str>) -> Result<Permission, Failure> {
        if let Some(s) = s {
            assert_eq!(s, root());
        }
        let n = self.checks.get() + 1;
        self.checks.set(n);
        let mut p = self.permission;
        if n >= self.revoke_at {
            p.generation += 1;
        }
        Ok(p)
    }
    fn rows(&self, _: Option<&str>) -> Result<Vec<Value>, Failure> {
        self.reads.set(self.reads.get() + 1);
        self.rows.clone()
    }
    fn now(&self) -> f64 {
        self.now
    }
    fn next_id(&mut self) -> Result<String, Failure> {
        self.ids += 1;
        Ok(format!("op-{}", self.ids))
    }
    fn notify(&mut self, s: Signal, h: Handle, v: Value) {
        assert!(h.try_lock().is_ok());
        self.events.push((s, h, v));
    }
}
pub struct Setup {
    pub host: Host,
    pub cards: Cards,
    pub backend: Backend,
}
pub fn setup() -> Setup {
    Setup {
        host: Host::default(),
        cards: Cards::new(&actor(&["read", "control"]), 1),
        backend: Backend {
            permission: Permission {
                generation: 1,
                available: true,
                manage: true,
            },
            checks: Cell::new(0),
            revoke_at: usize::MAX,
            now: 10.,
            ids: 0,
            rows: Ok(vec![json!({"connector":"mail"})]),
            events: vec![],
            reads: Cell::new(0),
        },
    }
}
pub fn account() -> Value {
    json!({"type":"account"})
}
pub fn session() -> Value {
    json!({"type":"session","session_id":root()})
}
pub fn query(owner: Value, id: &str) -> Value {
    json!({"owner":owner,"op_id":id})
}
pub fn answer(owner: Value, id: &str, result: Value) -> Value {
    json!({"owner":owner,"op_id":id,"result":result})
}
pub fn request(owner: Value) -> Value {
    json!({"owner":owner,"connectors":["mail"],"reconnect":true})
}
pub fn fail(h: &Handle, name: &str) {
    h.lock()
        .unwrap()
        .transition(name, TargetState::Failed, Actor::BackendWatcher, None)
        .unwrap();
}
pub fn error(v: Value, code: i32, reason: &str) {
    assert_eq!(v["error"]["code"], code, "{v}");
    assert_eq!(v["error"]["data"]["reason"], reason, "{v}");
    assert!(v.get("result").is_none());
}
impl Setup {
    pub fn mount(&mut self) -> WithConnections<'_, Host, Backend> {
        WithConnections {
            host: &mut self.host,
            owner: &mut self.backend,
            cards: &mut self.cards,
        }
    }
    pub fn send(&mut self, m: &str, p: Value) -> Value {
        let mut t = link();
        if p["owner"]["type"] == "session" {
            let r = rpc(
                &mut t,
                &mut Host::default(),
                "session.resume",
                json!({"session_id":root()}),
            );
            assert!(r.get("result").is_some(), "{r}");
        }
        rpc(&mut t, &mut self.mount(), m, p)
    }
    pub fn ok(&mut self, m: &str, p: Value) -> Value {
        let v = self.send(m, p);
        assert!(v.get("result").is_some(), "{v}");
        v["result"].clone()
    }
    pub fn register(&self, targets: Vec<Target>) -> Handle {
        self.cards
            .register(ConnectionOperation::new("op-1", targets, &root(), "work", 10.).unwrap())
            .unwrap()
    }
    pub fn start(&mut self) -> Value {
        self.ok(CONNECT, json!({"owner":account(),"connectors":["mail"]}))
    }
    pub fn handle(&self) -> Handle {
        self.backend.events[0].1.clone()
    }
}
