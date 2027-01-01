#[path = "transfer/prompts.rs"]
pub mod fixture;
#[path = "transfer/approval_queue.rs"]
pub mod support;
use amateras_agent::{
    gateway::runtime_bootstrap::Grant,
    tui_gateway::{
        contracts::base::PROTOCOL,
        method_ctx::{Handler, PromptResolver, WithPrompts},
        session_transports::Transport,
    },
};
use fixture::*;
use std::sync::Mutex;
use support::*;

fn viewer() -> Transport {
    let caps = ["read", "submit", "control", "approve", "respond", "create"]
        .into_iter()
        .map(|s| format!("session:{s}"))
        .collect();
    let grant = Grant {
        subject: "user".into(),
        profile_id: "work".into(),
        instance_id: "here".into(),
        purpose: "interactive".into(),
        scope: "profile".into(),
        via: None,
        refuse_restart_wait: false,
        capabilities: caps,
    };
    Transport::new(grant, "epoch", 1, json!({"sources":[],"parameters":[]})).unwrap()
}
#[derive(Default)]
struct Host {
    revoked: bool,
}
impl Handler for Host {
    fn owns(&self, a: &AuthorityConnection, id: &str) -> bool {
        !self.revoked && a.subject() == "user" && id == "s"
    }
    fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
        true
    }
    fn call(&mut self, _: &AuthorityConnection, m: &str, _: &Value) -> ControlResult {
        assert_eq!(
            m, "session.resume",
            "approval must never reach legacy handlers"
        );
        Ok(
            json!({"session_id":"s","stored_session_id":"s","messages":[],"message_count":0,"running":true,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":3,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
        )
    }
}
struct External {
    stale: bool,
}
impl PromptResolver for External {
    fn current(&self, s: &Scope, g: i64) -> bool {
        !self.stale && s == &scope() && g == 3
    }
    fn pending(&self, id: &str) -> bool {
        matches!(id, "remote" | "q")
    }
    fn resolve(
        &mut self,
        _: &str,
        _: &str,
        _: i64,
        id: &str,
        _: Response<'_>,
    ) -> ControlResult<bool> {
        assert_eq!(id, "remote");
        Ok(true)
    }
}
struct Live {
    host: Host,
    p: PendingControls,
    t: Transport,
    resolver: External,
    now: f64,
    s: Scope,
    requests: Mutex<ServerRequests>,
}
const LIST: &str = "approval.pending";
const ACK: &str = "approval.received";
const RESPOND: &str = "approval.respond";
fn sid() -> Value {
    json!({"session_id":"s"})
}
fn ack(id: &str) -> Value {
    json!({"session_id":"s","request_id":id})
}
impl Live {
    fn new() -> Self {
        let mut x = Self {
            host: Host::default(),
            p: controls(),
            t: viewer(),
            resolver: External { stale: false },
            now: 10.,
            s: scope(),
            requests: Mutex::default(),
        };
        x.ok("session.resume", sid());
        x
    }
    fn rpc(&mut self, m: &str, p: Value) -> Value {
        let mut h = WithPrompts {
            host: &mut self.host,
            resolver: &mut self.resolver,
            prompts: &mut self.p,
            now: self.now,
            batches: Clarifications {
                scope: &self.s,
                requests: &self.requests,
                transport: 1,
            },
        };
        self.t
            .receive(
                &mut h,
                &json!({"jsonrpc":"2.0","id":8,"method":m,"params":p}).to_string(),
                0,
            )
            .unwrap()
    }
    fn ok(&mut self, m: &str, p: Value) -> Value {
        let mut r = self.rpc(m, p);
        assert!(r["error"].is_null(), "{m} {r}");
        r["result"].take()
    }
    fn list(&mut self) -> Value {
        self.ok(LIST, sid())["approvals"].take()
    }
    fn received(&mut self, id: &str) -> bool {
        self.ok(ACK, ack(id))["acknowledged"].as_bool().unwrap()
    }
}
fn check(case: &str, kind: &str) {
    let read = case == "reader";
    let mut x = Live::new();
    let mut a = data("a");
    a["kind"] = json!(kind);
    a["command"] = json!("private");
    a["description"] = json!("private");
    a["runs_on"] = json!("host");
    a["boundary"] = json!({"detail":"internal"});
    a["effect"] = json!({"hidden":"facts"});
    if kind == "schedule" {
        a["jobs"] = json!([{"index":3,"name":"private","summary":"private","hidden":"internal"},{"index":1}])
    }
    let first = open(&mut x.p, "r", data("z"));
    let rx =
        x.p.register_gateway(request("r", &a, None), 10., |v| {
            if v == "private" {
                json!("masked")
            } else {
                v.clone()
            }
        })
        .unwrap();
    question(&mut x.p);
    let mut params = decision();
    if kind == "schedule" {
        params["include"] = json!([3, 1, 3])
    }
    match case {
        "replay" | "resume" | "reader" | "drain" => {
            if case == "resume" {
                x.t = viewer();
                x.now = 15.;
                let r = x.ok("session.resume", sid());
                assert_eq!(r["prompts"][1]["remaining_s"], 5.);
                assert_eq!(r["prompts"][1]["command"], "masked");
            }
            if case == "drain" {
                x.t.draining(true)
            }
            let v = x.list();
            assert_eq!(v.as_array().unwrap().len(), 2);
            assert_eq!(v[0]["request_id"], "z");
            assert_eq!(v[1]["request_id"], "a");
            assert_eq!(v[1]["command"], "masked");
            assert_eq!(v[1]["description"], "masked");
            assert!(
                v[1].get("runs_on").is_none()
                    && v[1].get("effect").is_none()
                    && v[1].get("boundary").is_none()
            );
            assert_eq!(v[1]["allow_permanent"], true);
            if kind == "command" {
                assert!(v[1].get("kind").is_none())
            } else {
                assert_eq!(v[1]["kind"], kind)
            }
            if kind == "schedule" {
                assert_eq!(
                    v[1]["jobs"],
                    json!([{"index":3,"name":"masked","summary":"masked"},{"index":1}])
                )
            }
            assert!(!v.to_string().contains("private"));
            assert!(x.received("a") && x.received("a") && x.received("z"));
            assert!(!x.received("q") && !x.received("missing"));
            assert_eq!(x.list(), v);
            assert_eq!(x.p.take_events().len(), 3);
            if read {
                let reader = actor_with(json!(["session:read"]));
                assert_eq!(
                    x.p.replay_approvals(&reader, &sid(), false, 11., |_| false)
                        .unwrap()["approvals"],
                    v
                );
                assert_eq!(
                    x.p.replay_approvals(&reader, &ack("a"), true, 11., |_| false)
                        .unwrap()["acknowledged"],
                    true
                );
                assert_eq!(
                    x.p.respond(
                        &reader,
                        "approval",
                        &params,
                        11.,
                        |_, _, _, _, _| unreachable!()
                    )
                    .unwrap_err()
                    .reason,
                    "permission_denied"
                );
            }
        }
        "stale" | "stream" | "detached" | "revoked" | "foreign" | "wrong_session" | "clock"
        | "malformed" => {
            let mut list = sid();
            let mut received = ack("a");
            match case {
                "stale" => x.resolver.stale = true,
                "stream" => x.s.stream_generation = 6,
                "detached" => {
                    x.ok(
                        "session.detach",
                        json!({"session_id":"s","subscription_id":"sub"}),
                    );
                }
                "revoked" => x.host.revoked = true,
                "foreign" => {
                    list["profile"] = json!("other");
                    received["profile"] = json!("other")
                }
                "wrong_session" => {
                    list["session_id"] = json!("other");
                    received["session_id"] = json!("other")
                }
                "clock" => x.now = f64::NAN,
                _ => {
                    list["request_id"] = json!("a");
                    received["request_id"] = json!(" ")
                }
            }
            for (m, p) in [(LIST, list), (ACK, received)] {
                let r = x.rpc(m, p);
                assert!(r["error"].is_object(), "{m} {r}");
            }
            assert_eq!(x.p.take_events().len(), 3);
        }
        "rpc" | "native" | "typed" | "withdraw" | "timeout" | "before" => {
            let expected = match case {
                "rpc" | "before" => {
                    if case == "before" {
                        x.now = 19.999;
                    }
                    assert_eq!(x.ok(RESPOND, params.clone())["status"], "resolved");
                    Settlement::Answer {
                        choice: Choice::Once,
                        include: (kind == "schedule").then_some(vec![1, 3]),
                        reason: None,
                    }
                }
                "native" => {
                    let q = x.p.gateway_queue(10.).unwrap();
                    q.card_rendered("r", "a", true);
                    assert!(q
                        .answer_card("r", "a", &owner(), true, Choice::Once)
                        .unwrap());
                    expected_answer(Choice::Once)
                }
                "typed" => {
                    let q = x.p.gateway_queue(10.).unwrap();
                    assert_eq!(
                        q.answer_text("r", &owner(), reply_text(&["a".into()], Choice::Deny))
                            .unwrap(),
                        [Choice::Deny]
                    );
                    expected_answer(Choice::Deny)
                }
                "withdraw" => {
                    assert!(x.p.gateway_queue(10.).unwrap().withdraw("r", "a", "gone"));
                    Settlement::Withdrawn("gone".into())
                }
                _ => {
                    x.now = 20.;
                    Settlement::Expired
                }
            };
            assert!(!x.received("a"));
            assert_eq!(rx.try_recv().unwrap(), expected);
            assert_eq!(x.ok(RESPOND, params)["status"], "already_resolved");
            let v = x.list();
            assert_eq!(v.as_array().unwrap().len(), usize::from(case != "timeout"));
            let events = x.p.take_events();
            assert_eq!(
                events
                    .iter()
                    .filter(|e| e["type"] == "approval.settled" && e["payload"]["prompt_id"] == "a")
                    .count(),
                1
            );
            assert!(!events.iter().any(|e| e["type"] == "clarify.settled"));
            if case == "timeout" {
                assert_eq!(first.try_recv().unwrap(), Settlement::Expired)
            }
        }
        _ => unreachable!(),
    }
    assert!(first.try_recv().is_err() && rx.try_recv().is_err())
}
macro_rules! variants{
 ($($case:ident),*)=>{$(
 mod $case{
    #[test]fn command(){super::check(stringify!($case),"command")}
    #[test]fn access(){super::check(stringify!($case),"access")}
    #[test]fn network(){super::check(stringify!($case),"network")}
    #[test]fn schedule(){super::check(stringify!($case),"schedule")}
    #[test]fn edit(){super::check(stringify!($case),"schedule_edit")}
 }
 )*}
}
variants!(
    replay,
    resume,
    reader,
    drain,
    stale,
    stream,
    detached,
    revoked,
    foreign,
    wrong_session,
    clock,
    malformed,
    rpc,
    native,
    typed,
    withdraw,
    timeout,
    before
);

#[test]
fn mixed_owner_and_external_resolver() {
    let mut x = Live::new();
    let rx = open(&mut x.p, "r", data("a"));
    x.p.register(&data("remote"), None, 10., Value::clone)
        .unwrap();
    x.p.register(&data("inactive"), None, 10., Value::clone)
        .unwrap();
    assert_eq!(x.list().as_array().unwrap().len(), 2);
    assert!(x.received("remote"));
    assert!(!x.received("inactive"));
    let mut p = decision();
    p["prompt_id"] = json!("remote");
    assert_eq!(x.ok(RESPOND, p)["status"], "resolved");
    assert!(!x.received("remote"));
    assert!(x.received("a"));
    assert!(rx.try_recv().is_err());
}
#[test]
fn no_legacy_approval_replay() {
    let mut t = viewer();
    let mut h = Host::default();
    for (m, p) in [("session.resume", sid()), (LIST, sid()), (ACK, ack("a"))] {
        let r = t
            .receive(
                &mut h,
                &json!({"jsonrpc":"2.0","id":8,"method":m,"params":p}).to_string(),
                0,
            )
            .unwrap();
        if m != "session.resume" {
            assert_eq!(r["error"]["message"], "unknown_method", "{r}")
        }
    }
}

#[test]
fn two_viewers_one_answer() {
    let mut x = Live::new();
    let rx = open(&mut x.p, "r", data("a"));
    assert!(x.received("a"));
    let mut original = std::mem::replace(&mut x.t, viewer());
    x.ok("session.resume", sid());
    assert!(x.received("a"));
    assert_eq!(x.ok(RESPOND, decision())["status"], "resolved");
    std::mem::swap(&mut x.t, &mut original);
    let mut deny = decision();
    deny["choice"] = json!("deny");
    assert_eq!(x.ok(RESPOND, deny)["status"], "already_resolved");
    assert!(!x.received("a"));
    assert_eq!(rx.try_recv().unwrap(), expected_answer(Choice::Once));
    assert!(rx.try_recv().is_err());
    assert_eq!(x.p.take_events().len(), 2);
}

#[test]
fn lease_release_racing_with_viewer_has_one_outcome() {
    let reg = Registry::default();
    let lease = reg.acquire("r", Some(Arc::new(|_| Ok(()))));
    let mut x = Live::new();
    let rx =
        x.p.register_gateway(request("r", &data("a"), Some(&lease)), 10., Value::clone)
            .unwrap();
    let obs = x.p.gateway_queue(10.).unwrap().observe("r", "a").unwrap();
    let start = std::sync::Barrier::new(2);
    let status = std::thread::scope(|threads| {
        threads.spawn(|| {
            start.wait();
            lease.release();
        });
        start.wait();
        x.ok(RESPOND, decision())["status"].clone()
    });
    let result = rx.try_recv().unwrap();
    assert_eq!(obs.try_recv().unwrap(), result);
    match result {
        Settlement::Answer {
            choice: Choice::Once,
            ..
        } => assert_eq!(status, "resolved"),
        Settlement::Withdrawn(cause) => {
            assert_eq!(cause, "dispatch_ended");
            assert_eq!(status, "already_resolved")
        }
        _ => panic!("unexpected settlement"),
    }
    assert_eq!(x.list(), json!([]));
    assert_eq!(x.p.take_events().len(), 2);
}
