#[path = "transfer/automation.rs"]
mod fixture;
use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_contract::AuthorityRefusal,
        session_control_actions::Effect,
        session_controls::{AuthorityConnection, ControlResult},
    },
    tui_gateway::{
        contracts::base::PROTOCOL,
        method_ctx::{Handler, Outgoing},
        methods_session_control::{AutomationHost, Controls, Refresh, WithAutomation},
        session_transports::Transport,
    },
};
use fixture::*;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::VecDeque;
const READ: &str = "session.control.read";
const WRITE: &str = "session.control";

#[derive(Default)]
struct Host {
    revoked: bool,
    foreign: bool,
    busy: bool,
    no_prompt: bool,
    fail_render: bool,
    events: VecDeque<Value>,
    sent: u64,
    effects: Vec<Effect>,
}
impl Handler for Host {
    fn owns(&self, _: &AuthorityConnection, s: &str) -> bool {
        !self.revoked && s == "s"
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, _: &Value) -> ControlResult {
        if name == "session.resume" {
            return Ok(
                json!({"session_id":"s","stored_session_id":"root","messages":[],"message_count":0,"running":false,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":0,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
            );
        }
        Err(AuthorityRefusal::new("unsupported"))
    }
    fn next_outgoing(&mut self, _: &AuthorityConnection) -> Option<Outgoing> {
        let e = self.events.pop_front()?;
        self.sent += 1;
        Some(Outgoing::Event {
            session: e["session_id"].as_str().unwrap().to_owned(),
            sequence: self.sent,
            name: e["type"].as_str().unwrap().to_owned(),
            payload: e["payload"].clone(),
        })
    }
}
impl AutomationHost for Host {
    fn check_binding(
        &self,
        _: &AuthorityConnection,
        sid: &str,
        key: &str,
        action: Option<&str>,
    ) -> ControlResult<()> {
        if sid != "s" || key != "root" || self.foreign {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        if action.is_some() && self.busy {
            return Err(AuthorityRefusal::new("busy"));
        }
        Ok(())
    }
    fn continuation(&self, state: &Value) -> ControlResult<Option<String>> {
        if self.fail_render {
            return Err(AuthorityRefusal::new("render_error"));
        }
        assert_eq!(state["status"], "active");
        Ok((!self.no_prompt).then(|| "再開".into()))
    }
    fn scheduler(&mut self, sid: &str, key: &str, e: Effect) {
        assert_eq!(sid, "s");
        assert_eq!(key, "root");
        self.effects.push(e)
    }
    fn emit_control(&mut self, e: Value) {
        self.events.push_back(e)
    }
}
struct Client {
    t: Transport,
    restricted: Option<AuthorityConnection>,
    host: Host,
    db: Connection,
    controls: Controls,
}
impl Client {
    fn new() -> Self {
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
        let t = Transport::new(grant, "epoch", 1, json!({"sources":[],"parameters":[]})).unwrap();
        Self {
            t,
            restricted: None,
            host: Host::default(),
            db: seed(),
            controls: Controls::new("work", "s", "root").unwrap(),
        }
    }
    fn full() -> Self {
        let mut c = Self::new();
        let r = c.call("session.resume", json!({"session_id":"s"}));
        assert!(r.get("result").is_some(), "{r}");
        c
    }
    // Transport requires all interactive capabilities. Exercise narrower
    // authorities at the handler boundary, without changing that handshake.
    fn open(caps: &[&str]) -> Self {
        let mut c = Self::new();
        let caps: Vec<_> = caps.iter().map(|s| format!("session:{s}")).collect();
        let mut actor = AuthorityConnection::new(
            "work",
            "inst",
            &json!({"user_id":"owner","capabilities":caps}),
            false,
        )
        .unwrap();
        actor.attach("s", 0, |_, _, _| true).unwrap();
        c.restricted = Some(actor);
        c
    }
    fn call(&mut self, m: &str, p: Value) -> Value {
        let mut h = WithAutomation {
            host: &mut self.host,
            db: &mut self.db,
            controls: &mut self.controls,
            now: 100.,
        };
        if let Some(actor) = &self.restricted {
            return match h.call(actor, m, &p) {
                Ok(v) => json!({"result":v}),
                Err(e) => json!({"error":{"message":e.reason}}),
            };
        }
        let request = json!({"jsonrpc":"2.0","id":7,"method":m,"params":p});
        let r = self.t.receive(&mut h, &request.to_string(), 0).unwrap();
        assert_eq!(r["id"], 7);
        r
    }
    fn poll(&mut self) -> ControlResult<Option<Value>> {
        let mut h = WithAutomation {
            host: &mut self.host,
            db: &mut self.db,
            controls: &mut self.controls,
            now: 100.,
        };
        self.t.poll(&mut h, 1)
    }
    fn read(&mut self) -> Value {
        let r = self.call(READ, json!({"session_id":"s","profile":"work"}));
        assert!(r.get("result").is_some(), "{r}");
        r["result"]["control"].clone()
    }
    fn action(&mut self, name: &str, args: Value) -> Value {
        self.call(WRITE, json!({"session_id":"s","action":name,"args":args}))
    }
    fn deny(&mut self, m: &str, p: Value) {
        let old = self.db.total_changes();
        let r = self.call(m, p);
        assert!(r.get("error").is_some(), "{r}");
        assert!(r.get("result").is_none());
        assert_eq!(self.db.total_changes(), old);
        assert!(self.host.events.is_empty());
        assert!(self.host.effects.is_empty());
    }
    fn refresh(&mut self, cause: Refresh) -> bool {
        self.controls
            .refresh(&self.db, 100., cause, |e| self.host.emit_control(e))
            .unwrap()
    }
}
#[test]
fn read_is_passive() {
    let mut c = Client::open(&["read"]);
    let before = c.db.total_changes();
    let view = c.read();
    assert_eq!(view["goal"]["title"], "修正");
    assert!(!view.to_string().contains("private"));
    assert_eq!(view, c.read());
    assert_eq!(before, c.db.total_changes());
    assert!(c.poll().unwrap().is_none());
}
#[test]
fn binding() {
    for (p, s, r) in [
        ("", "s", "root"),
        ("work", " ", "root"),
        ("work", "s", "　"),
    ] {
        assert!(Controls::new(p, s, r).is_err())
    }
}
#[test]
fn dispatch_without_wrapper() {
    let mut c = Client::full();
    let req = json!({"jsonrpc":"2.0","id":1,"method":READ,"params":{"session_id":"s"}});
    assert_eq!(c.t.dispatch(&mut c.host, &req)["error"]["code"], -32601);
}
#[test]
fn prompt_permission() {
    let mut c = Client::open(&["read", "control"]);
    let original = get(&c.db, "goal:root");
    let r = c.action("goal.resume", json!({}));
    assert!(r.get("error").is_some());
    assert_eq!(get(&c.db, "goal:root"), original);
    assert!(c.host.events.is_empty());
    c.host.no_prompt = true;
    assert_eq!(
        c.action("goal.resume", json!({}))["result"]["dispatch"]["type"],
        "exec"
    );
}
#[test]
fn render_failure() {
    let mut c = Client::full();
    c.host.fail_render = true;
    let original = c.read();
    assert_eq!(
        c.action("goal.resume", json!({}))["error"]["message"],
        "render_error"
    );
    assert_eq!(c.read(), original);
    assert!(c.host.events.is_empty());
}
#[test]
fn read_while_busy() {
    let mut c = Client::full();
    c.host.busy = true;
    assert!(c.read().is_object());
}
#[test]
fn drain_read() {
    let mut c = Client::full();
    c.t.draining(true);
    assert!(c.read().is_object());
}
#[test]
fn revoked_before_emit() {
    let mut c = Client::full();
    assert!(c.refresh(Refresh::Command));
    c.host.revoked = true;
    assert!(c.poll().is_err());
}
#[test]
fn empty_stream() {
    let mut c = Client::full();
    c.db = database();
    assert!(!c.refresh(Refresh::Tool));
    assert!(!c.refresh(Refresh::PostTurn));
    assert!(c.refresh(Refresh::Command));
    assert!(!c.refresh(Refresh::Tool));
    assert_eq!(c.host.events.len(), 1);
}
#[test]
fn clearing_last_row() {
    let mut c = Client::full();
    assert!(c.refresh(Refresh::Tool));
    c.db = database();
    assert!(!c.refresh(Refresh::PostTurn));
    assert!(c.refresh(Refresh::Tool));
    assert!(!c.refresh(Refresh::Tool));
    assert_eq!(c.host.events[1]["payload"]["control"]["revision"], "");
}
#[test]
fn visible_changes_only() {
    let mut c = Client::full();
    assert!(c.refresh(Refresh::Tool));
    assert!(!c.refresh(Refresh::Tool));
    let mut g = get(&c.db, "goal:root");
    g["private"] = 42.into();
    put(&c.db, "goal:root", g.clone());
    assert!(!c.refresh(Refresh::Tool));
    g["turns_used"] = 4.into();
    put(&c.db, "goal:root", g);
    assert!(c.refresh(Refresh::Tool));
    assert!(c.refresh(Refresh::PostTurn));
    assert_eq!(c.host.events.len(), 3);
}
#[test]
fn replay_order() {
    let mut c = Client::full();
    for name in ["goal.pause", "loop.stop", "heartbeat.clear"] {
        let r = c.action(name, json!({}));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(
            event["params"]["payload"]["control"],
            r["result"]["control"]
        );
    }
    let r = c.call(
        "session.events.since",
        json!({"session_id":"s","last_sequence":1,"replay_epoch":"epoch"}),
    );
    assert_eq!(r["result"]["events"][0]["seq"], 2, "{r}");
    assert_eq!(r["result"]["events"][1]["seq"], 3);
    assert_eq!(r["result"]["events"][1]["payload"]["control"], c.read());
}
#[test]
fn read_only_after_close() {
    let mut c = Client::full();
    c.t.close();
    c.deny(READ, json!({"session_id":"s"}))
}
#[test]
fn trimmed_action() {
    let mut c = Client::full();
    let r = c.action("  goal.pause  ", Value::Null);
    assert_eq!(r["result"]["control"]["goal"]["status"], "paused");
}
#[test]
fn missing_args() {
    let mut c = Client::full();
    let r = c.call(WRITE, json!({"session_id":"s","action":"goal.pause"}));
    assert_eq!(r["result"]["control"]["goal"]["status"], "paused");
}

fn blocked(scenario: &str) -> Client {
    match scenario {
        "read_only" => Client::open(&["read"]),
        "before_resume" => Client::new(),
        "draining" => {
            let mut c = Client::full();
            c.t.draining(true);
            c
        }
        "busy" => {
            let mut c = Client::full();
            c.host.busy = true;
            c
        }
        "revoked" => {
            let mut c = Client::full();
            c.host.revoked = true;
            c
        }
        "foreign" => {
            let mut c = Client::full();
            c.host.foreign = true;
            c
        }
        "wrong_root" => {
            let mut c = Client::full();
            c.controls = Controls::new("work", "s", "second").unwrap();
            c
        }
        "wrong_profile" => {
            let mut c = Client::full();
            c.controls = Controls::new("other", "s", "root").unwrap();
            c
        }
        "wrong_session" => {
            let mut c = Client::full();
            c.controls = Controls::new("work", "other", "root").unwrap();
            c
        }
        "detached" => {
            let mut c = Client::full();
            let r = c.call(
                "session.detach",
                json!({"session_id":"s","subscription_id":"sub"}),
            );
            assert_eq!(r["result"]["detached"], true, "{r}");
            c
        }
        _ => panic!("unknown setup"),
    }
}
macro_rules! denied_case {
    ($test:ident) => {
        #[test]
        fn $test() {
            let mut c = blocked(stringify!($test));
            c.deny(WRITE, params());
        }
    };
}
mod goal_pause {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"goal.pause","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod goal_resume {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"goal.resume","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert_eq!(r["result"]["dispatch"]["message"], "再開");
        assert!(r["result"]["goal_resume"].is_string());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod goal_clear {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"goal.clear","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod goal_unwait {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"goal.unwait","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod goal_edit {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"goal.edit","args":{"expected_title":"修正","text":"確認"}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod subgoal_add {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"subgoal.add","args":{"text":"C"}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod subgoal_remove {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":1}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod subgoal_clear {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"subgoal.clear","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod loop_pause {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"loop.pause","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod loop_resume {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"loop.resume","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod loop_stop {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"loop.stop","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod heartbeat_pause {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"heartbeat.pause","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod heartbeat_resume {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"heartbeat.resume","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
mod heartbeat_clear {
    use super::*;
    fn params() -> Value {
        json!({"session_id":"s","action":"heartbeat.clear","args":{}})
    }
    denied_case!(read_only);
    denied_case!(before_resume);
    denied_case!(draining);
    denied_case!(busy);
    denied_case!(revoked);
    denied_case!(foreign);
    denied_case!(wrong_root);
    denied_case!(wrong_profile);
    denied_case!(wrong_session);
    denied_case!(detached);
    #[test]
    fn once() {
        let mut c = Client::full();
        let r = c.call(WRITE, params());
        assert!(r.get("result").is_some(), "{r}");
        let view = c.read();
        assert_eq!(r["result"]["control"], view);
        assert_eq!(c.host.events.len(), 1);
        assert!(!c.refresh(Refresh::Tool));
        let event = c.poll().unwrap().unwrap();
        assert_eq!(event["params"]["session_id"], "s");
        assert_eq!(event["params"]["type"], "session.control.update");
        assert_eq!(event["params"]["payload"], json!({"control":view}));
        assert!(c.poll().unwrap().is_none());
        assert!(r["result"].get("goal_resume").is_none());
    }
    #[test]
    fn bad_scope() {
        let mut c = Client::full();
        let mut p = params();
        p["profile"] = "elsewhere".into();
        c.deny(WRITE, p)
    }
    #[test]
    fn cannot_inject() {
        let mut c = Client::full();
        let mut p = params();
        p["args"]["command"] = "unknown".into();
        c.deny(WRITE, p)
    }
}
#[test]
fn invalid_action_gate() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":"goal.gate"}))
}
#[test]
fn invalid_action_add_gate() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":"goal.gate.add"}))
}
#[test]
fn invalid_action_nested() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":"goal.edit.x"}))
}
#[test]
fn invalid_action_empty() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":""}))
}
#[test]
fn invalid_action_spaces() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":"　"}))
}
#[test]
fn invalid_action_unknown() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":"goal.run"}))
}
#[test]
fn invalid_action_shell() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":"shell.exec"}))
}
#[test]
fn invalid_action_upper() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":"GOAL.RESUME"}))
}
#[test]
fn invalid_action_multi() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"goal.pause\\nloop.resume"}),
    )
}
#[test]
fn invalid_action_missing() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":null}))
}
#[test]
fn invalid_action_bool() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":true}))
}
#[test]
fn invalid_action_number() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":1}))
}
#[test]
fn invalid_action_array() {
    let mut c = Client::full();
    c.deny(WRITE, json!({"session_id":"s","action":["goal.resume"]}))
}
#[test]
fn invalid_action_object() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":{"action":"goal.pause"}}),
    )
}
#[test]
fn invalid_read_profile() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":"s","profile":"other"}))
}
#[test]
fn invalid_read_owner() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":"other"}))
}
#[test]
fn invalid_read_blank() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":""}))
}
#[test]
fn invalid_read_null() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":null}))
}
#[test]
fn invalid_read_unknown() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":"s","limit":1}))
}
#[test]
fn invalid_read_injection() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":"s","physical":"root"}))
}
#[test]
fn invalid_read_action() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":"s","action":"goal.pause"}))
}
#[test]
fn invalid_read_args() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":"s","args":{}}))
}
#[test]
fn invalid_read_numeric() {
    let mut c = Client::full();
    c.deny(READ, json!({"session_id":1}))
}
#[test]
fn invalid_index_float() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":1.3}}),
    )
}
#[test]
fn invalid_index_zero() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":0}}),
    )
}
#[test]
fn invalid_index_negative() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":-1}}),
    )
}
#[test]
fn invalid_index_string() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":"1"}}),
    )
}
#[test]
fn invalid_index_boolean() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":true}}),
    )
}
#[test]
fn invalid_index_null() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":null}}),
    )
}
#[test]
fn invalid_index_overflow() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":2147483648_u64}}),
    )
}
#[test]
fn invalid_index_array() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":[1]}}),
    )
}
#[test]
fn invalid_index_object() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":{"i":1}}}),
    )
}
#[test]
fn invalid_index_high() {
    let mut c = Client::full();
    c.deny(
        WRITE,
        json!({"session_id":"s","action":"subgoal.remove","args":{"index":3}}),
    )
}
