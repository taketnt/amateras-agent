#[path = "transfer/prompts.rs"]
pub mod fixture;
use fixture::*;

use amateras_agent::{
    gateway::runtime_bootstrap::Grant,
    tui_gateway::{
        contracts::base::PROTOCOL,
        method_ctx::{Handler, PromptResolver, WithPrompts},
        session_transports::Transport,
    },
};
use std::sync::{mpsc::Receiver, Mutex};
fn grant(scope: &str) -> Grant {
    Grant {
        subject: "owner".into(),
        profile_id: "work".into(),
        instance_id: "here".into(),
        purpose: "interactive".into(),
        scope: scope.into(),
        via: None,
        refuse_restart_wait: false,
        capabilities: ["read", "submit", "control", "approve", "respond", "create"]
            .into_iter()
            .map(|s| format!("session:{s}"))
            .collect(),
    }
}
fn transport(scope: &str) -> Transport {
    Transport::new(
        grant(scope),
        "epoch",
        1,
        json!({"sources":[],"parameters":[]}),
    )
    .unwrap()
}

#[derive(Default)]
struct Owner {
    revoked: bool,
    old: bool,
    restore_mode: &'static str,
    restored: Vec<Value>,
    calls: Vec<String>,
}
impl Handler for Owner {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        !self.revoked && sid == "s"
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, _: &Value) -> ControlResult {
        self.calls.push(name.into());
        if name == "clarify.respond" {
            return match self.restore_mode {
                "error" => Err(AuthorityRefusal::new("busy")),
                "bad_id" => Ok(json!({"prompt_id":"other","status":"resolved"})),
                "bad_status" => Ok(json!({"prompt_id":"saved","status":"ignored"})),
                "previous" => Ok(json!({"prompt_id":"saved","status":"already_resolved"})),
                _ => Ok(json!({"prompt_id":"saved","status":"resolved"})),
            };
        }
        if name == "session.resume" {
            return Ok(
                json!({"session_id":"s","stored_session_id":"s","messages":[],"message_count":0,"running":true,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":if self.old{2}else{3},"pending":[],"prompts":self.restored,"info":{"desktop_protocol":PROTOCOL}}),
            );
        }
        Err(AuthorityRefusal::new("unsupported"))
    }
}
#[derive(Default)]
struct Resolver {
    mode: &'static str,
    calls: Vec<Value>,
}
impl PromptResolver for Resolver {
    fn current(&self, s: &Scope, g: i64) -> bool {
        self.mode != "stale" && s.stream_generation == 5 && g == 3
    }
    fn pending(&self, id: &str) -> bool {
        self.mode != "inactive" && self.mode != id
    }
    fn resolve(
        &mut self,
        user: &str,
        sid: &str,
        g: i64,
        id: &str,
        response: Response<'_>,
    ) -> ControlResult<bool> {
        assert_eq!((user, sid, g), ("owner", "s", 3));
        let v = match response {
            Response::Approval(ch, include) => {
                json!({"choice":format!("{ch:?}").to_lowercase(),"include":include})
            }
            Response::Clarify(answer) => json!({"answer":answer}),
        };
        self.calls.push(json!({"id":id,"value":v}));
        if self.mode == "busy" {
            return Err(AuthorityRefusal::new("busy"));
        }
        Ok(self.mode != "race")
    }
}
const APPROVE: &str = "approval.respond";
const CLARIFY: &str = "clarify.respond";
const LOCK: &str = "clarify.lock";
const RESUME: &str = "session.resume";
const EVENTS: &str = "session.events.since";
fn sid() -> Value {
    json!({"session_id":"s"})
}
struct Test {
    t: Transport,
    h: Owner,
    r: Resolver,
    p: PendingControls,
    s: Scope,
    requests: Mutex<ServerRequests>,
    now: f64,
    viewer: u64,
}
impl Test {
    fn new() -> Self {
        Self {
            t: transport("profile"),
            h: Owner::default(),
            r: Resolver::default(),
            p: controls(),
            s: scope(),
            requests: Mutex::default(),
            now: 11.0,
            viewer: 1,
        }
    }
    fn live() -> Self {
        let mut x = Self::new();
        x.pass(RESUME, sid());
        x
    }
    fn ready() -> Self {
        let mut x = Self::live();
        x.enable(true);
        x
    }
    fn enable(&mut self, on: bool) {
        self.pass("client.capabilities", json!({"server_requests":on}));
    }
    fn host(&mut self) -> (&mut Transport, WithPrompts<'_, Owner, Resolver>) {
        (
            &mut self.t,
            WithPrompts {
                host: &mut self.h,
                resolver: &mut self.r,
                prompts: &mut self.p,
                batches: Clarifications {
                    scope: &self.s,
                    requests: &self.requests,
                    transport: self.viewer,
                },
                now: self.now,
            },
        )
    }
    fn receive(&mut self, v: Value) -> Option<Value> {
        let (t, mut host) = self.host();
        t.receive(&mut host, &v.to_string(), 0)
    }
    fn rpc(&mut self, m: &str, p: Value) -> Value {
        let r = self
            .receive(json!({"jsonrpc":"2.0","id":8,"method":m,"params":p}))
            .unwrap();
        assert_eq!(r["id"], 8);
        r
    }
    fn pass(&mut self, m: &str, p: Value) -> Value {
        let v = self.rpc(m, p);
        assert!(v.get("result").is_some(), "{v}");
        v["result"].clone()
    }
    fn fail(&mut self, m: &str, p: Value) {
        let v = self.rpc(m, p);
        assert!(v.get("error").is_some(), "{v}");
        assert!(self.r.calls.is_empty());
    }
    fn poll(&mut self) -> Option<Value> {
        let (t, mut host) = self.host();
        t.poll(&mut host, 0).unwrap()
    }
    fn register(&self, id: &str) -> Receiver<Value> {
        self.requests
            .lock()
            .unwrap()
            .register(self.s.clone(), id, &questions(), &[1, 2])
            .unwrap()
            .1
    }
    fn detach(&mut self) {
        self.pass(
            "session.detach",
            json!({"session_id":"s","subscription_id":"sub"}),
        );
    }
    fn ask(&mut self) -> Value {
        let (t, host) = self.host();
        t.ask(
            &host,
            "s",
            "clarify",
            &json!({"session_id":"s","questions":[{"qid":"one","question":"?"}]}),
            0,
            60,
        )
        .unwrap()
    }
}

mod approval {
    use super::*;
    #[test]
    fn status() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        assert_eq!(
            x.pass(APPROVE, decision()),
            json!({"status":"resolved","prompt_id":"a"})
        );
    }
    #[test]
    fn once() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(APPROVE, decision());
        assert_eq!(x.pass(APPROVE, decision())["status"], "already_resolved");
        assert_eq!(x.r.calls.len(), 1);
    }
    #[test]
    fn identity() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(APPROVE, decision());
        assert_eq!(x.r.calls[0]["id"], "a");
    }
    #[test]
    fn event() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(APPROVE, decision());
        let e = x.p.take_events();
        assert_eq!(e.len(), 3);
        assert_eq!(e[2]["type"], "approval.settled");
    }
    #[test]
    fn expired() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.now = 26.0;
        assert_eq!(x.pass(APPROVE, decision())["status"], "already_resolved");
        assert!(x.r.calls.is_empty());
    }
    #[test]
    fn inactive() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "a";
        assert_eq!(x.pass(APPROVE, decision())["status"], "already_resolved");
        assert!(x.r.calls.is_empty());
    }
    #[test]
    fn race() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "race";
        assert_eq!(x.pass(APPROVE, decision())["status"], "already_resolved");
        assert_eq!(x.r.calls.len(), 1);
    }
    #[test]
    fn error() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "busy";
        assert!(x.rpc(APPROVE, decision()).get("error").is_some());
        x.r.mode = "";
        assert_eq!(x.pass(APPROVE, decision())["status"], "resolved");
    }
    #[test]
    fn draining() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.t.draining(true);
        assert_eq!(x.pass(APPROVE, decision())["status"], "resolved");
    }
    #[test]
    fn revoked() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.h.revoked = true;
        x.fail(APPROVE, decision());
    }
    #[test]
    fn stale() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "stale";
        x.fail(APPROVE, decision());
    }
    #[test]
    fn stream() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.s.stream_generation = 6;
        x.fail(APPROVE, decision());
    }
    #[test]
    fn profile() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.s.profile = "other".into();
        x.fail(APPROVE, decision());
    }
    #[test]
    fn detached() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.detach();
        x.fail(APPROVE, decision());
    }
    #[test]
    fn clock() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.now = f64::NAN;
        x.fail(APPROVE, decision());
    }
    #[test]
    fn advanced() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.p.advance(4).unwrap();
        x.fail(APPROVE, decision());
    }
    #[test]
    fn closed() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.t.close();
        x.fail(APPROVE, decision());
    }
    #[test]
    fn empty() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["prompt_id"] = json!("");
        x.fail(APPROVE, p);
    }
    #[test]
    fn wrong_kind() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["prompt_id"] = json!("q");
        x.fail(APPROVE, p);
    }
    #[test]
    fn nil() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["prompt_id"] = json!(null);
        x.fail(APPROVE, p);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["prompt_id"] = json!(2);
        x.fail(APPROVE, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["execution_generation"] = json!(0);
        x.fail(APPROVE, p);
    }
    #[test]
    fn old() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["execution_generation"] = json!(2);
        x.fail(APPROVE, p);
    }
    #[test]
    fn newer() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["execution_generation"] = json!(4);
        x.fail(APPROVE, p);
    }
    #[test]
    fn text() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["execution_generation"] = json!("3");
        x.fail(APPROVE, p);
    }
    #[test]
    fn float() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["execution_generation"] = json!(3.1);
        x.fail(APPROVE, p);
    }
    #[test]
    fn flag() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["execution_generation"] = json!(true);
        x.fail(APPROVE, p);
    }
    #[test]
    fn wrong_session() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["session_id"] = json!("other");
        x.fail(APPROVE, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["session_id"] = json!("");
        x.fail(APPROVE, p);
    }
    #[test]
    fn missing_session() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["session_id"] = json!(null);
        x.fail(APPROVE, p);
    }
    #[test]
    fn user() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["user_id"] = json!("other");
        x.fail(APPROVE, p);
    }
    #[test]
    fn cap() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["capabilities"] = json!([]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn other_profile() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["profile"] = json!("other");
        x.fail(APPROVE, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["data"] = json!({});
        x.fail(APPROVE, p);
    }
    #[test]
    fn wrong_field() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = decision();
        p["answer"] = json!("once");
        x.fail(APPROVE, p);
    }
}

mod clarification {
    use super::*;
    #[test]
    fn status() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        assert_eq!(
            x.pass(CLARIFY, reply()),
            json!({"status":"resolved","prompt_id":"q"})
        );
    }
    #[test]
    fn once() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(CLARIFY, reply());
        assert_eq!(x.pass(CLARIFY, reply())["status"], "already_resolved");
        assert_eq!(x.r.calls.len(), 1);
    }
    #[test]
    fn identity() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(CLARIFY, reply());
        assert_eq!(x.r.calls[0]["id"], "q");
    }
    #[test]
    fn event() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(CLARIFY, reply());
        let e = x.p.take_events();
        assert_eq!(e.len(), 3);
        assert_eq!(e[2]["type"], "clarify.settled");
    }
    #[test]
    fn expired() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.now = 26.0;
        assert_eq!(x.pass(CLARIFY, reply())["status"], "already_resolved");
        assert!(x.r.calls.is_empty());
    }
    #[test]
    fn inactive() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "q";
        assert_eq!(x.pass(CLARIFY, reply())["status"], "already_resolved");
        assert!(x.r.calls.is_empty());
    }
    #[test]
    fn race() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "race";
        assert_eq!(x.pass(CLARIFY, reply())["status"], "already_resolved");
        assert_eq!(x.r.calls.len(), 1);
    }
    #[test]
    fn error() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "busy";
        assert!(x.rpc(CLARIFY, reply()).get("error").is_some());
        x.r.mode = "";
        assert_eq!(x.pass(CLARIFY, reply())["status"], "resolved");
    }
    #[test]
    fn draining() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.t.draining(true);
        assert_eq!(x.pass(CLARIFY, reply())["status"], "resolved");
    }
    #[test]
    fn revoked() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.h.revoked = true;
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn stale() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "stale";
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn stream() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.s.stream_generation = 6;
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn profile() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.s.profile = "other".into();
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn detached() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.detach();
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn clock() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.now = f64::NAN;
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn advanced() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.p.advance(4).unwrap();
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn closed() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        x.t.close();
        x.fail(CLARIFY, reply());
    }
    #[test]
    fn empty() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["prompt_id"] = json!("");
        x.fail(CLARIFY, p);
    }
    #[test]
    fn wrong_kind() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["prompt_id"] = json!("a");
        x.fail(CLARIFY, p);
    }
    #[test]
    fn nil() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["prompt_id"] = json!(null);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["prompt_id"] = json!(2);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["execution_generation"] = json!(0);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn old() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["execution_generation"] = json!(2);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn newer() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["execution_generation"] = json!(4);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn text() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["execution_generation"] = json!("3");
        x.fail(CLARIFY, p);
    }
    #[test]
    fn float() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["execution_generation"] = json!(3.1);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn flag() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["execution_generation"] = json!(true);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn wrong_session() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["session_id"] = json!("other");
        x.fail(CLARIFY, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["session_id"] = json!("");
        x.fail(CLARIFY, p);
    }
    #[test]
    fn missing_session() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["session_id"] = json!(null);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn user() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["user_id"] = json!("other");
        x.fail(CLARIFY, p);
    }
    #[test]
    fn cap() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["capabilities"] = json!([]);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn other_profile() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["profile"] = json!("other");
        x.fail(CLARIFY, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["data"] = json!({});
        x.fail(CLARIFY, p);
    }
    #[test]
    fn wrong_field() {
        let mut x = Test::live();
        card(&mut x.p);
        question(&mut x.p);
        let mut p = reply();
        p["choice"] = json!("once");
        x.fail(CLARIFY, p);
    }
}

mod schedule {
    use super::*;
    #[test]
    fn selected() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([1]);
        x.pass(APPROVE, p);
        assert_eq!(x.r.calls[0]["value"]["include"], json!([1]));
    }
    #[test]
    fn third() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([3]);
        x.pass(APPROVE, p);
        assert_eq!(x.r.calls[0]["value"]["include"], json!([3]));
    }
    #[test]
    fn ordered() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([3, 1]);
        x.pass(APPROVE, p);
        assert_eq!(x.r.calls[0]["value"]["include"], json!([1, 3]));
    }
    #[test]
    fn dedup() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([3, 3, 1, 1]);
        x.pass(APPROVE, p);
        assert_eq!(x.r.calls[0]["value"]["include"], json!([1, 3]));
    }
    #[test]
    fn nil() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!(null);
        x.fail(APPROVE, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn outside() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([2]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn foreign() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([1, 4]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn wrong() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!(["1"]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn object() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!({});
        x.fail(APPROVE, p);
    }
    #[test]
    fn scalar() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!(1);
        x.fail(APPROVE, p);
    }
    #[test]
    fn negative() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([-1]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([0]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn bools() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["include"] = json!([true]);
        x.fail(APPROVE, p);
    }
    #[test]
    fn deny() {
        let mut x = Test::live();
        jobs(&mut x.p);
        let mut p = decision();
        p["choice"] = json!("deny");
        x.pass(APPROVE, p);
        assert_eq!(x.r.calls[0]["value"]["choice"], "deny");
    }
}

mod reply_text {
    use super::*;
    #[test]
    fn empty() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!("");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!(null));
    }
    #[test]
    fn spaces() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!("   ");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!(null));
    }
    #[test]
    fn wide() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!("　");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!(null));
    }
    #[test]
    fn tab() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!("\t");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!(null));
    }
    #[test]
    fn japanese() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!("はい");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!("はい"));
    }
    #[test]
    fn trim() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!(" a ");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!(" a "));
    }
    #[test]
    fn literal() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!("skip");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!("skip"));
    }
    #[test]
    fn lines() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!("a\nb");
        x.pass(CLARIFY, p);
        assert_eq!(x.r.calls[0]["value"]["answer"], json!("a\nb"));
    }
    #[test]
    fn nil() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!(null);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn object() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!({});
        x.fail(CLARIFY, p);
    }
    #[test]
    fn list() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!(["a"]);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn flag() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!(true);
        x.fail(CLARIFY, p);
    }
    #[test]
    fn number() {
        let mut x = Test::live();
        question(&mut x.p);
        let mut p = reply();
        p["answer"] = json!(2);
        x.fail(CLARIFY, p);
    }
}

mod resume {
    use super::*;
    #[test]
    fn both() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        assert_eq!(
            x.pass(RESUME, sid())["prompts"].as_array().unwrap().len(),
            2
        );
    }
    #[test]
    fn approval() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        assert_eq!(x.pass(RESUME, sid())["prompts"][0]["prompt_id"], "a");
    }
    #[test]
    fn clarify() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        assert_eq!(x.pass(RESUME, sid())["prompts"][1]["question"], "which?");
    }
    #[test]
    fn timeout() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        assert_eq!(x.pass(RESUME, sid())["prompts"][0]["timeout_s"], 10);
    }
    #[test]
    fn remaining() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        assert_eq!(
            x.pass(RESUME, sid())["prompts"][0]["remaining_s"].as_f64(),
            Some(9.0)
        );
    }
    #[test]
    fn partial() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.now = 20.0;
        let v = x.pass(RESUME, sid());
        assert_eq!(v["prompts"].as_array().unwrap().len(), 1);
        assert_eq!(v["prompts"][0]["prompt_id"], "q");
    }
    #[test]
    fn expired() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.now = 30.0;
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn inactive() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.r.mode = "inactive";
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn duplicate() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        let v = x.pass(RESUME, sid());
        assert_eq!(v, x.pass(RESUME, sid()));
        assert_eq!(x.p.take_events().len(), 2);
    }
    #[test]
    fn clock() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(RESUME, sid());
        x.now = 16.5;
        assert_eq!(
            x.pass(RESUME, sid())["prompts"][1]["remaining_s"].as_f64(),
            Some(8.5)
        );
    }
    #[test]
    fn restore() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.h.restored.push(json!({"kind":"clarify","prompt_id":"saved","execution_generation":2,"choices":[],"restored":true}));
        assert_eq!(
            x.pass(RESUME, sid())["prompts"].as_array().unwrap().len(),
            3
        );
    }
    #[test]
    fn collision() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.h.restored.push(json!({"kind":"clarify","prompt_id":"q","execution_generation":3,"choices":[],"restored":true}));
        assert_eq!(
            x.pass(RESUME, sid())["prompts"].as_array().unwrap().len(),
            2
        );
    }
    #[test]
    fn stale() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.h.old = true;
        x.fail(RESUME, sid());
    }
    #[test]
    fn before() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.fail(APPROVE, decision());
    }
    #[test]
    fn after() {
        let mut x = Test::new();
        card(&mut x.p);
        question(&mut x.p);
        x.pass(RESUME, sid());
        x.pass(APPROVE, decision());
        x.pass(CLARIFY, reply());
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
}

mod resume_fields {
    use super::*;
    #[test]
    fn fraction() {
        let mut x = Test::new();
        x.p.register(&json!({"request_id":"a"}), Some(1.5), 10.0, Value::clone)
            .unwrap();
        let v = x.pass(RESUME, sid());
        assert!(v["prompts"][0].get("timeout_s").is_none());
        assert_eq!(v["prompts"][0]["remaining_s"].as_f64(), Some(0.5));
    }
    #[test]
    fn machine() {
        let mut x = Test::new();
        approve(&mut x.p, json!({"runs_on":"host","boundary":{"key":true}})).unwrap();
        let v = x.pass(RESUME, sid());
        assert!(v["prompts"][0].get("runs_on").is_none());
        assert!(v["prompts"][0].get("boundary").is_none());
    }
    #[test]
    fn jobs_list() {
        let mut x = Test::new();
        jobs(&mut x.p);
        assert_eq!(x.pass(RESUME, sid())["prompts"][0]["jobs"][1]["index"], 3);
    }
    #[test]
    fn edit() {
        let mut x = Test::new();
        approve(&mut x.p, json!({"edit":{"name":"change"}})).unwrap();
        assert_eq!(
            x.pass(RESUME, sid())["prompts"][0]["choices"],
            json!(["once", "deny"])
        );
    }
}

mod outgoing {
    use super::*;
    #[test]
    fn id() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        assert_eq!(x.poll().unwrap()["id"], "srq-a");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn wire() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        assert_eq!(x.poll().unwrap()["jsonrpc"], "2.0");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn method() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        assert_eq!(x.poll().unwrap()["method"], "clarify");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn once() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.poll().unwrap();
        assert!(x.poll().is_none());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn disabled() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.enable(false);
        assert!(x.poll().is_none());
        x.enable(true);
        assert!(x.poll().is_some());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn two() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let _next = x.register("srq-b");
        assert_eq!(x.poll().unwrap()["id"], "srq-a");
        assert_eq!(x.poll().unwrap()["id"], "srq-b");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn detach_then_resume() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.poll();
        x.detach();
        assert!(x.poll().is_none());
        x.pass(RESUME, sid());
        assert!(x.poll().is_some());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn reconnect() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.poll();
        x.t.reconnect(grant("profile")).unwrap();
        assert!(x.poll().is_none());
        x.pass(RESUME, sid());
        x.enable(true);
        assert!(x.poll().is_some());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn revoked() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.h.revoked = true;
        assert!(x.poll().is_none());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn changed() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.s.stream_generation = 6;
        assert!(x.poll().is_none());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn withdraw() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.requests.lock().unwrap().withdraw(&x.s, "srq-a", true);
        assert!(x.poll().is_none());
        assert_eq!(rx.try_recv().unwrap()["outcome"], "timed_out");
    }
    #[test]
    fn privacy() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        assert!(!x.poll().unwrap().to_string().contains("private"));
        assert!(rx.try_recv().is_err());
    }
}

mod locks {
    use super::*;
    #[test]
    fn first() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        assert_eq!(
            x.pass(LOCK, lock()),
            json!({"status":"ok","remaining":["two"]})
        );
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn second() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.pass(LOCK, lock());
        let mut p = lock();
        p["question_id"] = json!("two");
        assert_eq!(x.pass(LOCK, p)["remaining"], json!([]));
        assert_eq!(rx.try_recv().unwrap()["outcome"], "submitted");
    }
    #[test]
    fn closed() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.receive(answer());
        assert_eq!(x.pass(LOCK, lock())["status"], "expired");
        assert!(rx.try_recv().is_ok());
    }
    #[test]
    fn roundtrip() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.pass(LOCK, lock());
        assert_eq!(x.poll().unwrap()["params"]["answers"]["one"], "hello");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn replay() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.pass(LOCK, lock());
        assert_eq!(
            x.pass(EVENTS, sid())["open_requests"][0]["params"]["answers"]["one"],
            "hello"
        );
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn both() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let a = x.ask();
        let page = x.pass(EVENTS, sid());
        assert_eq!(page["open_requests"][0]["id"], a["id"]);
        assert_eq!(page["open_requests"][1]["id"], "srq-a");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn gone() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.receive(answer());
        assert_eq!(x.pass(EVENTS, sid())["open_requests"], json!([]));
        assert!(rx.try_recv().is_ok());
    }
    #[test]
    fn disabled() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.enable(false);
        assert_eq!(x.pass(EVENTS, sid())["open_requests"], json!([]));
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn unknown() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut p = lock();
        p["request_id"] = json!("srq-z");
        assert_eq!(x.pass(LOCK, p)["status"], "expired");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn detached() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.detach();
        assert_eq!(x.pass(LOCK, lock())["status"], "expired");
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn wrong_question() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut p = lock();
        p["question_id"] = json!("x");
        x.fail(LOCK, p);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn blank() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut p = lock();
        p["question_id"] = json!("");
        x.fail(LOCK, p);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn wrong_id() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut p = lock();
        p["request_id"] = json!(null);
        x.fail(LOCK, p);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn forge() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut p = lock();
        p["session_id"] = json!("s");
        x.fail(LOCK, p);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn other() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut p = lock();
        p["profile"] = json!("x");
        x.fail(LOCK, p);
        assert!(rx.try_recv().is_err());
    }
}

mod incoming {
    use super::*;
    #[test]
    fn submitted() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        assert!(x.receive(answer()).is_none());
        assert_eq!(rx.try_recv().unwrap()["outcome"], "submitted");
    }
    #[test]
    fn after_lock() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.pass(LOCK, lock());
        x.receive(answer());
        assert_eq!(
            rx.try_recv().unwrap()["answers"],
            json!({"one":"hello","two":"b"})
        );
    }
    #[test]
    fn once() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.receive(answer());
        x.receive(answer());
        assert!(rx.try_recv().is_ok());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn all_decline() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.receive(decline(4404));
        assert!(rx.try_recv().is_err());
        x.viewer = 2;
        x.receive(decline(-32601));
        assert_eq!(rx.try_recv().unwrap()["outcome"], "cancelled");
    }
    #[test]
    fn different() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.viewer = 10;
        x.receive(answer());
        assert!(rx.try_recv().is_ok());
    }
    #[test]
    fn same_viewer() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.receive(decline(4404));
        x.receive(decline(4404));
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn revoked() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.h.revoked = true;
        x.receive(answer());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn detached() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.detach();
        x.receive(answer());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn old() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.s.stream_generation = 7;
        x.receive(answer());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn other() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.s.profile = "other".into();
        x.receive(answer());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn busy() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.r.mode = "stale";
        x.receive(answer());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn closed() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        x.t.close();
        x.receive(answer());
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn local() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut v = answer();
        v["id"] = json!("server-1");
        x.receive(v);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn unknown() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut v = answer();
        v["id"] = json!("srq-missing");
        x.receive(v);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn wrong() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut v = answer();
        v["jsonrpc"] = json!("1.0");
        x.receive(v);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn invalid() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut v = answer();
        v["result"] = json!(false);
        x.receive(v);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn foreign() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut v = answer();
        v["result"] = json!({"answers":{"other":"v"}});
        x.receive(v);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn doubled() {
        let mut x = Test::ready();
        let rx = x.register("srq-a");
        let mut v = answer();
        v["error"] = json!({"code":1});
        x.receive(v);
        assert!(rx.try_recv().is_err());
    }
}
fn saved() -> Value {
    json!({"kind":"clarify","prompt_id":"saved","question":"restored","choices":[],"execution_generation":2,"restored":true,"deadline_at":20.0})
}
fn previous() -> Value {
    json!({"session_id":"s","execution_generation":2,"prompt_id":"saved","answer":"ok"})
}

mod recovery {
    use super::*;
    #[test]
    fn status() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        assert_eq!(x.pass(CLARIFY, previous())["status"], "resolved");
        assert!(x.r.calls.is_empty());
    }
    #[test]
    fn settled() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.pass(CLARIFY, previous());
        let e = x.p.take_events();
        assert_eq!(e.len(), 1);
        assert_eq!(
            e[0]["payload"],
            json!({"prompt_id":"saved","execution_generation":2})
        );
    }
    #[test]
    fn once() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.pass(CLARIFY, previous());
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 2);
    }
    #[test]
    fn closed() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.pass(CLARIFY, previous());
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn race() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restore_mode = "previous";
        assert_eq!(x.pass(CLARIFY, previous())["status"], "already_resolved");
        assert!(x.p.restored_window("saved").is_none());
    }
    #[test]
    fn failure() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restore_mode = "error";
        x.fail(CLARIFY, previous());
        assert!(x.p.restored_window("saved").is_some());
        assert!(x.p.take_events().is_empty());
    }
    #[test]
    fn status_mismatch() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restore_mode = "bad_status";
        x.fail(CLARIFY, previous());
        assert!(x.p.restored_window("saved").is_some());
        assert!(x.p.take_events().is_empty());
    }
    #[test]
    fn id_mismatch() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restore_mode = "bad_id";
        x.fail(CLARIFY, previous());
        assert!(x.p.restored_window("saved").is_some());
        assert!(x.p.take_events().is_empty());
    }
    #[test]
    fn retry() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restore_mode = "error";
        x.fail(CLARIFY, previous());
        x.h.restore_mode = "";
        x.pass(CLARIFY, previous());
        assert_eq!(x.p.take_events().len(), 1);
    }
    #[test]
    fn expired() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.now = 20.0;
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn late() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.now = 21.0;
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn clock() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.now = f64::NAN;
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn old() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.r.mode = "stale";
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.revoked = true;
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn detached() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.detach();
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn draining() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.t.draining(true);
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn wrong_stream() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.s.stream_generation = 4;
        x.fail(CLARIFY, previous());
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn approval() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        let mut p = decision();
        p["prompt_id"] = json!("saved");
        p["execution_generation"] = json!(2);
        x.fail(APPROVE, p);
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn oversize() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        let mut p = previous();
        p["answer"] = json!("a".repeat(16385));
        x.fail(CLARIFY, p);
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn other_generation() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        let mut p = previous();
        p["execution_generation"] = json!(3);
        x.fail(CLARIFY, p);
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn advance() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.p.advance(4).unwrap();
        assert_eq!(x.p.take_events()[0]["payload"]["execution_generation"], 2);
    }
    #[test]
    fn extend() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restored[0]["deadline_at"] = json!(100.0);
        x.now = 17.0;
        assert_eq!(
            x.pass(RESUME, sid())["prompts"][0]["remaining_s"].as_f64(),
            Some(3.0)
        );
    }
    #[test]
    fn shorten() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restored[0]["deadline_at"] = json!(12.0);
        assert_eq!(
            x.pass(RESUME, sid())["prompts"][0]["remaining_s"].as_f64(),
            Some(1.0)
        );
    }
    #[test]
    fn removed() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restored[0]["deadline_at"] = Value::Null;
        assert_eq!(
            x.pass(RESUME, sid())["prompts"][0]["deadline_at"].as_f64(),
            Some(20.0)
        );
    }
    #[test]
    fn rebind() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.pass(RESUME, sid());
        x.h.restored[0]["execution_generation"] = json!(3);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
}

mod restoration {
    use super::*;
    #[test]
    fn negative() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["execution_generation"] = json!(-1);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn zero() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["execution_generation"] = json!(0);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn future() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["execution_generation"] = json!(4);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["prompt_id"] = json!("");
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn nil() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["prompt_id"] = json!(null);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["restored"] = json!(false);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn approval() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["kind"] = json!("approval");
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["kind"] = json!("x");
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn expired() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["deadline_at"] = json!(10);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn deadline() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["deadline_at"] = json!(11);
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn bad_time() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["deadline_at"] = json!("20");
        assert_eq!(x.pass(RESUME, sid())["prompts"], json!([]));
    }
    #[test]
    fn duplicate() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored.push(saved());
        assert_eq!(
            x.pass(RESUME, sid())["prompts"].as_array().unwrap().len(),
            1
        );
    }
    #[test]
    fn open() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["deadline_at"] = Value::Null;
        x.pass(RESUME, sid());
        x.now = 100.0;
        x.pass(CLARIFY, previous());
    }
    #[test]
    fn same() {
        let mut x = Test::new();
        x.h.restored.push(saved());
        x.h.restored[0]["execution_generation"] = json!(3);
        x.pass(RESUME, sid());
        assert_eq!(x.p.restored_window("saved").unwrap().0, 3);
    }
}
