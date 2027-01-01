#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_controls::{AuthorityConnection, ControlResult},
    },
    tui_gateway::{contracts::base::PROTOCOL, method_ctx::Handler, session_transports::Transport},
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use temp::Temp;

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

use amateras_agent::gateway::session_contract::AuthorityRefusal;
#[derive(Default)]
struct Owner {
    generation: u64,
    revoked: bool,
    reply: Option<Value>,
    calls: Vec<Value>,
    busy: bool,
}
fn receipt() -> Value {
    json!({"admission_id":"a","ref":{"profile_id":"work","session_id":"s"},"sequence":1,"status":"started","outcome":null,"authority_epoch":1,"execution_generation":1})
}
impl Handler for Owner {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        !self.revoked && matches!(sid, "s" | "other")
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, p: &Value) -> ControlResult {
        if name == "session.resume" {
            return Ok(
                json!({"session_id":p["session_id"],"stored_session_id":p["session_id"],"messages":[],"message_count":0,"running":false,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":self.generation,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
            );
        }

        if name != "prompt.submit" {
            return Err(AuthorityRefusal::new("unsupported"));
        }
        self.calls.push(p.clone());
        if self.busy {
            return Err(AuthorityRefusal::new("busy"));
        }
        Ok(self.reply.clone().unwrap_or_else(receipt))
    }
}
fn rpc(t: &mut Transport, h: &mut Owner, method: &str, p: Value) -> Value {
    let q = json!({"jsonrpc":"2.0","id":7,"method":method,"params":p});
    let r = t.receive(h, &q.to_string(), 0).unwrap();
    assert_eq!(r["id"], 7);
    r
}
fn ok(t: &mut Transport, h: &mut Owner, method: &str, p: Value) -> Value {
    let r = rpc(t, h, method, p);
    assert!(r.get("error").is_none(), "{r}");
    r["result"].clone()
}
fn setup(temp: &Temp) -> (Transport, Owner) {
    let mut t = transport("profile");
    let mut h = Owner::default();
    ok(&mut t, &mut h, "session.resume", json!({"session_id":"s"}));
    t.enable_media("s", &temp.0.join("cache"), probe).unwrap();
    (t, h)
}
fn probe(data: &[u8], _: &str) -> Option<&'static str> {
    match data.first()? {
        b'A' => Some("audio"),
        b'V' => Some("video"),
        b'X' => Some("image"),
        _ => None,
    }
}

use amateras_agent::gateway::{
    session_runtime_workers::RuntimeWorkers,
    session_tui_side::{SideJob, SidePolicy, SideQueue},
};
#[derive(Default)]
struct Settings {
    blocked: bool,
    history: Vec<Value>,
    fail_history: bool,
    expanded: Option<String>,
    expansions: Vec<String>,
}
#[derive(Clone, Default)]
struct Policy(Arc<Mutex<Settings>>);
impl SidePolicy for Policy {
    fn allows(&self, actor: &AuthorityConnection, sid: &str, method: &str) -> bool {
        actor.profile() == "work"
            && actor.subject() == "owner"
            && matches!(sid, "s" | "other")
            && matches!(method, "prompt.background" | "prompt.btw")
            && !self.0.lock().unwrap().blocked
    }
    fn history(&self, _: &str) -> ControlResult<Vec<Value>> {
        let settings = self.0.lock().unwrap();
        if settings.fail_history {
            return Err(AuthorityRefusal::new("history_unavailable"));
        }
        Ok(settings.history.clone())
    }
    fn expand(&self, _: &str, p: &str) -> ControlResult<String> {
        let mut settings = self.0.lock().unwrap();
        settings.expansions.push(p.into());
        settings
            .expanded
            .clone()
            .ok_or_else(|| AuthorityRefusal::new("invalid_params"))
    }
}
struct Session {
    t: Transport,
    h: Owner,
    policy: Policy,
    runtime: RuntimeWorkers,
    temp: Temp,
}
impl Session {
    fn new() -> Self {
        Self::limited(1024, 8)
    }
    fn limited(bytes: u64, capacity: usize) -> Self {
        let temp = Temp::new();
        let (t, h) = setup(&temp);
        let mut this = Self {
            t,
            h,
            policy: Default::default(),
            runtime: Default::default(),
            temp,
        };
        this.enable("s", bytes, capacity);
        this
    }
    fn enable(&mut self, sid: &str, bytes: u64, capacity: usize) {
        let q = SideQueue::new(
            self.runtime.clone(),
            self.h.generation,
            self.policy.clone(),
            &self.temp.0.join("archive"),
            bytes,
            capacity,
        )
        .unwrap();
        self.t.enable_side(sid, q).unwrap();
    }
    fn queue(&mut self) -> &mut SideQueue {
        self.t.side_queue("s").unwrap()
    }
    fn workers(&self) -> usize {
        self.runtime
            .uncounted_runtime_work_units("work", 1, &Default::default())
            .len()
    }
    fn rpc(&mut self, name: &str, p: Value) -> Value {
        rpc(&mut self.t, &mut self.h, name, p)
    }
    fn call(&mut self, name: &str, p: Value) -> Value {
        ok(&mut self.t, &mut self.h, name, p)
    }
    fn submit(&mut self, method: &str, text: &str) -> String {
        self.call(method, json!({"session_id":"s","text":text}))["task_id"]
            .as_str()
            .unwrap()
            .into()
    }
    fn get(&mut self) -> SideJob {
        self.t.take_side(&self.h, "s").unwrap().unwrap()
    }
    fn finish(&mut self, job: SideJob, seq: u64) -> ControlResult<Option<Value>> {
        self.t.finish_side(&self.h, job, seq, "answer")
    }
    fn upload(&mut self, ext: &str, data: &str) -> Value {
        let method = if ext.is_empty() {
            "image.attach_bytes"
        } else {
            "media.attach_bytes"
        };
        let r = self.call(method, json!({"session_id":"s","data":data,"ext":ext}));
        json!({"path":r["path"],"mime":r["mime"]})
    }
    fn named(&mut self, method: &str, items: Value) -> SideJob {
        self.call(
            method,
            json!({"session_id":"s","text":"ask","attachments":items}),
        );
        self.get()
    }
    fn events(&mut self) -> Value {
        self.call(
            "session.events.since",
            json!({"session_id":"s","last_sequence":0,"replay_epoch":"epoch"}),
        )
    }
}

mod btw_dispatch {
    use super::*;
    #[test]
    fn reply() {
        let mut s = Session::new();
        let r = s.call("prompt.btw", json!({"session_id":"s","text":"Q"}));
        assert_eq!(r.as_object().unwrap().len(), 1);
        assert!(r["task_id"].as_str().unwrap().starts_with("btw_"));
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn identity() {
        let mut s = Session::new();
        let id = s.submit("prompt.btw", "Q");
        let j = s.get();
        assert_eq!(j.id(), id);
        assert_eq!(j.method(), "prompt.btw");
        assert_eq!(j.session(), "s");
        assert_eq!(j.subject(), "owner");
        assert_eq!(j.profile(), "work");
    }
    #[test]
    fn queued() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        assert_eq!(s.queue().pending(), 1);
        assert_eq!(s.workers(), 1);
        assert_eq!(s.queue().outstanding(), 1);
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn fifo() {
        let mut s = Session::new();
        let a = s.submit("prompt.btw", "Q");
        let b = s.submit("prompt.btw", "second");
        assert_ne!(a, b);
        assert_eq!(s.get().id(), a);
        assert_eq!(s.get().id(), b);
        assert!(s.t.take_side(&s.h, "s").unwrap().is_none());
    }
    #[test]
    fn foreign() {
        let mut s = Session::new();
        let p = json!({"session_id":"other","text":"ask"});
        assert!(s.rpc("prompt.btw", p).get("error").is_some());
        assert_eq!(s.queue().pending(), 0);
    }
    #[test]
    fn unconfigured() {
        let mut s = Session::new();
        s.call("session.resume", json!({"session_id":"other"}));
        assert!(s
            .rpc("prompt.btw", json!({"session_id":"other","text":"hi"}))
            .get("error")
            .is_some());
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn second_session() {
        let mut s = Session::new();
        s.call("session.resume", json!({"session_id":"other"}));
        s.enable("other", 64, 3);
        s.call("prompt.btw", json!({"session_id":"other","text":"hi"}));
        assert_eq!(s.queue().pending(), 0);
        let j = s.t.take_side(&s.h, "other").unwrap().unwrap();
        assert_eq!(j.session(), "other");
        assert_eq!(
            s.finish(j, 1).unwrap().unwrap()["params"]["session_id"],
            "other"
        );
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn denied() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().blocked = true;
        assert!(s
            .rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn closed() {
        let mut s = Session::new();
        s.t.close();
        assert!(s
            .rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))
            .get("error")
            .is_some());
    }
    #[test]
    fn stopping() {
        let mut s = Session::new();
        s.runtime.stop_authority_work();
        assert_eq!(
            s.rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "runtime_draining"
        );
    }
    #[test]
    fn draining() {
        let mut s = Session::new();
        s.t.draining(true);
        assert!(s
            .rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn owner() {
        let mut s = Session::new();
        s.h.revoked = true;
        assert_eq!(
            s.rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "permission_denied"
        );
    }
    #[test]
    fn policy_after_admit() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        s.policy.0.lock().unwrap().blocked = true;
        assert!(s.t.take_side(&s.h, "s").is_err());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn owner_after_admit() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        s.h.revoked = true;
        assert!(s.t.take_side(&s.h, "s").is_err());
        assert_eq!(s.queue().pending(), 1);
    }
    #[test]
    fn cancel_waiting() {
        let mut s = Session::new();
        let id = s.submit("prompt.btw", "Q");
        assert!(s.queue().cancel(&id));
        assert!(!s.queue().cancel(&id));
        assert_eq!(s.queue().pending(), 0);
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn cancel_middle() {
        let mut s = Session::new();
        let first = s.submit("prompt.btw", "Q");
        let second = s.submit("prompt.btw", "Q");
        let third = s.submit("prompt.btw", "Q");
        assert!(s.queue().cancel(&second));
        assert_eq!(s.get().id(), first);
        assert_eq!(s.get().id(), third);
    }
    #[test]
    fn cancel_unknown() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        assert!(!s.queue().cancel("other"));
        assert_eq!(s.queue().pending(), 1);
    }
    #[test]
    fn shutdown_pending() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        s.runtime.stop_authority_work();
        assert!(s.t.take_side(&s.h, "s").unwrap().is_none());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn detach_pending() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"sub"}),
        );
        assert_eq!(s.workers(), 0);
        assert!(s.t.side_queue("s").is_none());
    }
    #[test]
    fn gen_pending() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        s.queue().advance(1).unwrap();
        assert_eq!(s.queue().pending(), 0);
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn capacity() {
        let mut s = Session::new();
        for _ in 0..8 {
            s.submit("prompt.btw", "Q");
        }
        assert_eq!(
            s.rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "busy"
        );
        drop(s.get());
        s.submit("prompt.btw", "Q");
        assert_eq!(s.workers(), 8);
    }
}

mod btw_running {
    use super::*;
    #[test]
    fn payload() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        let id = j.id().to_owned();
        let r = s.finish(j, 7).unwrap().unwrap();
        assert_eq!(r["method"], "event");
        let e = &r["params"];
        assert_eq!(e["type"], "btw.complete");
        assert_eq!(e["seq"], 7);
        assert_eq!(e["payload"]["task_id"], id);
        assert_eq!(e["payload"]["text"], "answer");
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn replay() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        let r = s.finish(j, 1).unwrap().unwrap();
        assert_eq!(s.events()["events"], json!([r["params"]]));
    }
    #[test]
    fn order() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.finish(j, 1).unwrap();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        assert!(s.finish(j, 1).is_err());
        assert_eq!(s.events()["count"], 1);
    }
    #[test]
    fn zero() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        assert!(s.finish(j, 0).is_err());
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn cancel() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        assert!(s.queue().cancel(j.id()));
        assert!(j.cancelled());
        assert!(j.message(&json!({}), &()).is_err());
        assert!(j.files().is_err());
        assert_eq!(s.workers(), 1);
        assert!(s.finish(j, 1).unwrap().is_none());
        assert_eq!(s.workers(), 0);
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn generation() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.queue().advance(1).unwrap();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn same_generation() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.queue().advance(0).unwrap();
        assert!(!j.cancelled());
    }
    #[test]
    fn resume() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.h.generation = 1;
        s.call("session.resume", json!({"session_id":"s"}));
        assert_eq!(s.queue().generation(), 1);
        assert!(j.cancelled());
    }
    #[test]
    fn stale_resume() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.queue().advance(2).unwrap();
        assert!(s
            .rpc("session.resume", json!({"session_id":"s"}))
            .get("error")
            .is_some());
        assert!(j.cancelled());
        assert_eq!(s.queue().generation(), 2);
    }
    #[test]
    fn revoked() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.h.revoked = true;
        assert!(s.finish(j, 1).is_err());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn policy() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.policy.0.lock().unwrap().blocked = true;
        assert!(s.finish(j, 1).is_err());
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn close() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.t.close();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn detach() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"sub"}),
        );
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn wrong_detach() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"wrong"}),
        );
        assert!(s.finish(j, 1).unwrap().is_some());
    }
    #[test]
    fn reconnect() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.t.reconnect(grant("profile")).unwrap();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn wrong_reconnect() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        let mut g = grant("profile");
        g.instance_id = "wrong".into();
        assert!(s.t.reconnect(g).is_err());
        assert!(s.finish(j, 1).unwrap().is_some());
    }
    #[test]
    fn cross_link() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        let mut b = Session::new();
        let id = b.submit("prompt.btw", "Q");
        assert_eq!(id, j.id());
        assert!(b.finish(j, 1).is_err());
        let own = b.get();
        assert!(b.finish(own, 1).unwrap().is_some());
    }
    #[test]
    fn shutdown() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        s.runtime.stop_authority_work();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn drop_job() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        drop(j);
        assert_eq!(s.queue().outstanding(), 0);
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn drop_link() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        drop(s);
        assert!(j.cancelled());
    }
    #[test]
    fn capacity() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        for _ in 0..7 {
            s.submit("prompt.btw", "Q");
        }
        assert_eq!(
            s.rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "busy"
        );
        drop(j);
        s.submit("prompt.btw", "Q");
        assert_eq!(s.workers(), 8);
    }
    #[test]
    fn worker_thread() {
        let mut s = Session::new();
        s.submit("prompt.btw", "Q");
        let j = s.get();
        let h = std::thread::spawn(move || {
            assert_eq!(j.message(&json!({}), &()).unwrap(), "Q");
            j
        });
        let j = h.join().unwrap();
        assert!(s.finish(j, 1).unwrap().is_some());
    }
}

mod background_dispatch {
    use super::*;
    #[test]
    fn reply() {
        let mut s = Session::new();
        let r = s.call("prompt.background", json!({"session_id":"s","text":"Q"}));
        assert_eq!(r.as_object().unwrap().len(), 1);
        assert!(r["task_id"].as_str().unwrap().starts_with("bg_"));
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn identity() {
        let mut s = Session::new();
        let id = s.submit("prompt.background", "Q");
        let j = s.get();
        assert_eq!(j.id(), id);
        assert_eq!(j.method(), "prompt.background");
        assert_eq!(j.session(), "s");
        assert_eq!(j.subject(), "owner");
        assert_eq!(j.profile(), "work");
    }
    #[test]
    fn queued() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        assert_eq!(s.queue().pending(), 1);
        assert_eq!(s.workers(), 1);
        assert_eq!(s.queue().outstanding(), 1);
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn fifo() {
        let mut s = Session::new();
        let a = s.submit("prompt.background", "Q");
        let b = s.submit("prompt.background", "second");
        assert_ne!(a, b);
        assert_eq!(s.get().id(), a);
        assert_eq!(s.get().id(), b);
        assert!(s.t.take_side(&s.h, "s").unwrap().is_none());
    }
    #[test]
    fn foreign() {
        let mut s = Session::new();
        let p = json!({"session_id":"other","text":"ask"});
        assert!(s.rpc("prompt.background", p).get("error").is_some());
        assert_eq!(s.queue().pending(), 0);
    }
    #[test]
    fn unconfigured() {
        let mut s = Session::new();
        s.call("session.resume", json!({"session_id":"other"}));
        assert!(s
            .rpc(
                "prompt.background",
                json!({"session_id":"other","text":"hi"})
            )
            .get("error")
            .is_some());
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn second_session() {
        let mut s = Session::new();
        s.call("session.resume", json!({"session_id":"other"}));
        s.enable("other", 64, 3);
        s.call(
            "prompt.background",
            json!({"session_id":"other","text":"hi"}),
        );
        assert_eq!(s.queue().pending(), 0);
        let j = s.t.take_side(&s.h, "other").unwrap().unwrap();
        assert_eq!(j.session(), "other");
        assert_eq!(
            s.finish(j, 1).unwrap().unwrap()["params"]["session_id"],
            "other"
        );
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn denied() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().blocked = true;
        assert!(s
            .rpc("prompt.background", json!({"session_id":"s","text":"Q"}))
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn closed() {
        let mut s = Session::new();
        s.t.close();
        assert!(s
            .rpc("prompt.background", json!({"session_id":"s","text":"Q"}))
            .get("error")
            .is_some());
    }
    #[test]
    fn stopping() {
        let mut s = Session::new();
        s.runtime.stop_authority_work();
        assert_eq!(
            s.rpc("prompt.background", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "runtime_draining"
        );
    }
    #[test]
    fn draining() {
        let mut s = Session::new();
        s.t.draining(true);
        assert!(s
            .rpc("prompt.background", json!({"session_id":"s","text":"Q"}))
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn owner() {
        let mut s = Session::new();
        s.h.revoked = true;
        assert_eq!(
            s.rpc("prompt.background", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "permission_denied"
        );
    }
    #[test]
    fn policy_after_admit() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        s.policy.0.lock().unwrap().blocked = true;
        assert!(s.t.take_side(&s.h, "s").is_err());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn owner_after_admit() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        s.h.revoked = true;
        assert!(s.t.take_side(&s.h, "s").is_err());
        assert_eq!(s.queue().pending(), 1);
    }
    #[test]
    fn cancel_waiting() {
        let mut s = Session::new();
        let id = s.submit("prompt.background", "Q");
        assert!(s.queue().cancel(&id));
        assert!(!s.queue().cancel(&id));
        assert_eq!(s.queue().pending(), 0);
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn cancel_middle() {
        let mut s = Session::new();
        let first = s.submit("prompt.background", "Q");
        let second = s.submit("prompt.background", "Q");
        let third = s.submit("prompt.background", "Q");
        assert!(s.queue().cancel(&second));
        assert_eq!(s.get().id(), first);
        assert_eq!(s.get().id(), third);
    }
    #[test]
    fn cancel_unknown() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        assert!(!s.queue().cancel("other"));
        assert_eq!(s.queue().pending(), 1);
    }
    #[test]
    fn shutdown_pending() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        s.runtime.stop_authority_work();
        assert!(s.t.take_side(&s.h, "s").unwrap().is_none());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn detach_pending() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"sub"}),
        );
        assert_eq!(s.workers(), 0);
        assert!(s.t.side_queue("s").is_none());
    }
    #[test]
    fn gen_pending() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        s.queue().advance(1).unwrap();
        assert_eq!(s.queue().pending(), 0);
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn capacity() {
        let mut s = Session::new();
        for _ in 0..8 {
            s.submit("prompt.background", "Q");
        }
        assert_eq!(
            s.rpc("prompt.background", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "busy"
        );
        drop(s.get());
        s.submit("prompt.background", "Q");
        assert_eq!(s.workers(), 8);
    }
}

mod background_running {
    use super::*;
    #[test]
    fn payload() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        let id = j.id().to_owned();
        let r = s.finish(j, 7).unwrap().unwrap();
        assert_eq!(r["method"], "event");
        let e = &r["params"];
        assert_eq!(e["type"], "background.complete");
        assert_eq!(e["seq"], 7);
        assert_eq!(e["payload"]["task_id"], id);
        assert_eq!(e["payload"]["text"], "answer");
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn replay() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        let r = s.finish(j, 1).unwrap().unwrap();
        assert_eq!(s.events()["events"], json!([r["params"]]));
    }
    #[test]
    fn order() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.finish(j, 1).unwrap();
        s.submit("prompt.background", "Q");
        let j = s.get();
        assert!(s.finish(j, 1).is_err());
        assert_eq!(s.events()["count"], 1);
    }
    #[test]
    fn zero() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        assert!(s.finish(j, 0).is_err());
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn cancel() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        assert!(s.queue().cancel(j.id()));
        assert!(j.cancelled());
        assert!(j.message(&json!({}), &()).is_err());
        assert!(j.files().is_err());
        assert_eq!(s.workers(), 1);
        assert!(s.finish(j, 1).unwrap().is_none());
        assert_eq!(s.workers(), 0);
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn generation() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.queue().advance(1).unwrap();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn same_generation() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.queue().advance(0).unwrap();
        assert!(!j.cancelled());
    }
    #[test]
    fn resume() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.h.generation = 1;
        s.call("session.resume", json!({"session_id":"s"}));
        assert_eq!(s.queue().generation(), 1);
        assert!(j.cancelled());
    }
    #[test]
    fn stale_resume() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.queue().advance(2).unwrap();
        assert!(s
            .rpc("session.resume", json!({"session_id":"s"}))
            .get("error")
            .is_some());
        assert!(j.cancelled());
        assert_eq!(s.queue().generation(), 2);
    }
    #[test]
    fn revoked() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.h.revoked = true;
        assert!(s.finish(j, 1).is_err());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn policy() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.policy.0.lock().unwrap().blocked = true;
        assert!(s.finish(j, 1).is_err());
        assert_eq!(s.events()["count"], 0);
    }
    #[test]
    fn close() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.t.close();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn detach() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"sub"}),
        );
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn wrong_detach() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"wrong"}),
        );
        assert!(s.finish(j, 1).unwrap().is_some());
    }
    #[test]
    fn reconnect() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.t.reconnect(grant("profile")).unwrap();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
    }
    #[test]
    fn wrong_reconnect() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        let mut g = grant("profile");
        g.instance_id = "wrong".into();
        assert!(s.t.reconnect(g).is_err());
        assert!(s.finish(j, 1).unwrap().is_some());
    }
    #[test]
    fn cross_link() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        let mut b = Session::new();
        let id = b.submit("prompt.background", "Q");
        assert_eq!(id, j.id());
        assert!(b.finish(j, 1).is_err());
        let own = b.get();
        assert!(b.finish(own, 1).unwrap().is_some());
    }
    #[test]
    fn shutdown() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        s.runtime.stop_authority_work();
        assert!(j.cancelled());
        assert!(s.finish(j, 1).unwrap().is_none());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn drop_job() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        drop(j);
        assert_eq!(s.queue().outstanding(), 0);
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn drop_link() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        drop(s);
        assert!(j.cancelled());
    }
    #[test]
    fn capacity() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        for _ in 0..7 {
            s.submit("prompt.background", "Q");
        }
        assert_eq!(
            s.rpc("prompt.background", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "busy"
        );
        drop(j);
        s.submit("prompt.background", "Q");
        assert_eq!(s.workers(), 8);
    }
    #[test]
    fn worker_thread() {
        let mut s = Session::new();
        s.submit("prompt.background", "Q");
        let j = s.get();
        let h = std::thread::spawn(move || {
            assert_eq!(j.message(&json!({}), &()).unwrap(), "Q");
            j
        });
        let j = h.join().unwrap();
        assert!(s.finish(j, 1).unwrap().is_some());
    }
}

use amateras_agent::tui_gateway::side_attachments::LocalDecoder;
fn modes(image: &str, audio: &str, video: &str) -> Value {
    json!({"config":{"agent":{"image_input_mode":image,"audio_input_mode":audio,"video_input_mode":video}}})
}
fn native() -> Value {
    modes("native", "native", "native")
}
struct Decoder;
impl LocalDecoder for Decoder {
    fn wav(&self, _: &str, data: &[u8]) -> Option<Vec<u8>> {
        assert_eq!(data, b"A");
        Some(b"converted".to_vec())
    }
    fn frames(&self, _: &str, data: &[u8]) -> Option<Vec<Vec<u8>>> {
        assert_eq!(data, b"V");
        Some(vec![b"GIF89a".to_vec(), vec![255, 216, 255]])
    }
}
struct Frames(usize, bool);
impl LocalDecoder for Frames {
    fn frames(&self, _: &str, _: &[u8]) -> Option<Vec<Vec<u8>>> {
        let mut v = vec![b"GIF87a".to_vec(); self.0];
        if self.1 {
            v.push(b"bad".to_vec())
        }
        Some(v)
    }
    fn wav(&self, _: &str, _: &[u8]) -> Option<Vec<u8>> {
        Some(vec![])
    }
}
fn note(j: &SideJob, route: &Value, kind: &str) {
    let v = j.message(route, &()).unwrap();
    let text = v.as_str().unwrap();
    assert!(text.contains(kind), "{text}");
    assert!(text.contains(&j.files().unwrap()[0]));
    assert!(text.ends_with("\n\nask"));
}

mod native_parts {
    use super::*;
    #[test]
    fn png() {
        let mut s = Session::new();
        let f = s.upload("", "iVBORw0KGgo=");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1]["image_url"]["url"],
            "data:image/png;base64,iVBORw0KGgo="
        );
    }
    #[test]
    fn gif() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
    }
    #[test]
    fn jpeg() {
        let mut s = Session::new();
        let f = s.upload("", "/9j/");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn webp() {
        let mut s = Session::new();
        let f = s.upload("", "UklGRgAAAABXRUJQ");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1]["image_url"]["url"],
            "data:image/webp;base64,UklGRgAAAABXRUJQ"
        );
    }
    #[test]
    fn clip_mp3() {
        let mut s = Session::new();
        let f = s.upload("mp3", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"mp3","data":"QQ=="}})
        );
    }
    #[test]
    fn clip_wav() {
        let mut s = Session::new();
        let f = s.upload("wav", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"QQ=="}})
        );
    }
    #[test]
    fn clip_m4a() {
        let mut s = Session::new();
        let f = s.upload("m4a", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_aac() {
        let mut s = Session::new();
        let f = s.upload("aac", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_ogg() {
        let mut s = Session::new();
        let f = s.upload("ogg", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_oga() {
        let mut s = Session::new();
        let f = s.upload("oga", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_opus() {
        let mut s = Session::new();
        let f = s.upload("opus", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_flac() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_weba() {
        let mut s = Session::new();
        let f = s.upload("weba", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_aiff() {
        let mut s = Session::new();
        let f = s.upload("aiff", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_aif() {
        let mut s = Session::new();
        let f = s.upload("aif", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_amr() {
        let mut s = Session::new();
        let f = s.upload("amr", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn clip_mp4() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_m4v() {
        let mut s = Session::new();
        let f = s.upload("m4v", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_mov() {
        let mut s = Session::new();
        let f = s.upload("mov", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_mkv() {
        let mut s = Session::new();
        let f = s.upload("mkv", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_avi() {
        let mut s = Session::new();
        let f = s.upload("avi", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_mpeg() {
        let mut s = Session::new();
        let f = s.upload("mpeg", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_mpg() {
        let mut s = Session::new();
        let f = s.upload("mpg", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_3gp() {
        let mut s = Session::new();
        let f = s.upload("3gp", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_wmv() {
        let mut s = Session::new();
        let f = s.upload("wmv", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_flv() {
        let mut s = Session::new();
        let f = s.upload("flv", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn clip_webm() {
        let mut s = Session::new();
        let f = s.upload("webm", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
    #[test]
    fn webm_audio() {
        let mut s = Session::new();
        let f = s.upload("webm", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn mkv_audio() {
        let mut s = Session::new();
        let f = s.upload("mkv", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn mp4_audio() {
        let mut s = Session::new();
        let f = s.upload("mp4", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn container_3gp_audio() {
        let mut s = Session::new();
        let f = s.upload("3gp", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(
            v[1],
            json!({"type":"input_audio","input_audio":{"format":"wav","data":"Y29udmVydGVk"}})
        );
    }
    #[test]
    fn ogg_video() {
        let mut s = Session::new();
        let f = s.upload("ogg", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Decoder).unwrap();
        assert_eq!(v[0], json!({"type":"text","text":"ask"}));
        assert_eq!(v[1]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(v[2]["image_url"]["url"], "data:image/jpeg;base64,/9j/");
    }
}

mod text_notes {
    use super::*;
    #[test]
    fn png() {
        let mut s = Session::new();
        let f = s.upload("", "iVBORw0KGgo=");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "vision_analyze");
    }
    #[test]
    fn gif() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "vision_analyze");
    }
    #[test]
    fn jpeg() {
        let mut s = Session::new();
        let f = s.upload("", "/9j/");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "vision_analyze");
    }
    #[test]
    fn webp() {
        let mut s = Session::new();
        let f = s.upload("", "UklGRgAAAABXRUJQ");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "vision_analyze");
    }
    #[test]
    fn clip_mp3() {
        let mut s = Session::new();
        let f = s.upload("mp3", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_wav() {
        let mut s = Session::new();
        let f = s.upload("wav", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_m4a() {
        let mut s = Session::new();
        let f = s.upload("m4a", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_aac() {
        let mut s = Session::new();
        let f = s.upload("aac", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_ogg() {
        let mut s = Session::new();
        let f = s.upload("ogg", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_oga() {
        let mut s = Session::new();
        let f = s.upload("oga", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_opus() {
        let mut s = Session::new();
        let f = s.upload("opus", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_flac() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_weba() {
        let mut s = Session::new();
        let f = s.upload("weba", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_aiff() {
        let mut s = Session::new();
        let f = s.upload("aiff", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_aif() {
        let mut s = Session::new();
        let f = s.upload("aif", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_amr() {
        let mut s = Session::new();
        let f = s.upload("amr", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn clip_mp4() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_m4v() {
        let mut s = Session::new();
        let f = s.upload("m4v", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_mov() {
        let mut s = Session::new();
        let f = s.upload("mov", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_mkv() {
        let mut s = Session::new();
        let f = s.upload("mkv", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_avi() {
        let mut s = Session::new();
        let f = s.upload("avi", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_mpeg() {
        let mut s = Session::new();
        let f = s.upload("mpeg", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_mpg() {
        let mut s = Session::new();
        let f = s.upload("mpg", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_3gp() {
        let mut s = Session::new();
        let f = s.upload("3gp", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_wmv() {
        let mut s = Session::new();
        let f = s.upload("wmv", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_flv() {
        let mut s = Session::new();
        let f = s.upload("flv", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn clip_webm() {
        let mut s = Session::new();
        let f = s.upload("webm", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
    #[test]
    fn webm_audio() {
        let mut s = Session::new();
        let f = s.upload("webm", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn mkv_audio() {
        let mut s = Session::new();
        let f = s.upload("mkv", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn mp4_audio() {
        let mut s = Session::new();
        let f = s.upload("mp4", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn container_3gp_audio() {
        let mut s = Session::new();
        let f = s.upload("3gp", "QQ==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "audio file");
    }
    #[test]
    fn ogg_video() {
        let mut s = Session::new();
        let f = s.upload("ogg", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &modes("text", "text", "text"), "video");
    }
}

mod retention {
    use super::*;
    #[test]
    fn png() {
        let mut s = Session::new();
        let f = s.upload("", "iVBORw0KGgo=");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn gif() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn jpeg() {
        let mut s = Session::new();
        let f = s.upload("", "/9j/");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn webp() {
        let mut s = Session::new();
        let f = s.upload("", "UklGRgAAAABXRUJQ");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_mp3() {
        let mut s = Session::new();
        let f = s.upload("mp3", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_wav() {
        let mut s = Session::new();
        let f = s.upload("wav", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_m4a() {
        let mut s = Session::new();
        let f = s.upload("m4a", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_aac() {
        let mut s = Session::new();
        let f = s.upload("aac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_ogg() {
        let mut s = Session::new();
        let f = s.upload("ogg", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_oga() {
        let mut s = Session::new();
        let f = s.upload("oga", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_opus() {
        let mut s = Session::new();
        let f = s.upload("opus", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_flac() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_weba() {
        let mut s = Session::new();
        let f = s.upload("weba", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_aiff() {
        let mut s = Session::new();
        let f = s.upload("aiff", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_aif() {
        let mut s = Session::new();
        let f = s.upload("aif", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_amr() {
        let mut s = Session::new();
        let f = s.upload("amr", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_mp4() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_m4v() {
        let mut s = Session::new();
        let f = s.upload("m4v", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_mov() {
        let mut s = Session::new();
        let f = s.upload("mov", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_mkv() {
        let mut s = Session::new();
        let f = s.upload("mkv", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_avi() {
        let mut s = Session::new();
        let f = s.upload("avi", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_mpeg() {
        let mut s = Session::new();
        let f = s.upload("mpeg", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_mpg() {
        let mut s = Session::new();
        let f = s.upload("mpg", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_3gp() {
        let mut s = Session::new();
        let f = s.upload("3gp", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_wmv() {
        let mut s = Session::new();
        let f = s.upload("wmv", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_flv() {
        let mut s = Session::new();
        let f = s.upload("flv", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn clip_webm() {
        let mut s = Session::new();
        let f = s.upload("webm", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn webm_audio() {
        let mut s = Session::new();
        let f = s.upload("webm", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn mkv_audio() {
        let mut s = Session::new();
        let f = s.upload("mkv", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn mp4_audio() {
        let mut s = Session::new();
        let f = s.upload("mp4", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn container_3gp_audio() {
        let mut s = Session::new();
        let f = s.upload("3gp", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
    #[test]
    fn ogg_video() {
        let mut s = Session::new();
        let f = s.upload("ogg", "Vg==");
        let j = s.named("prompt.background", json!([f]));
        let p = f["path"].as_str().unwrap();
        let original = std::fs::read(p).unwrap();
        std::fs::remove_file(p).unwrap();
        let files = j.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0]).unwrap(), original);
        assert!(std::path::Path::new(&files[0]).starts_with(s.temp.0.join("archive")));
    }
}

mod btw_media {
    use super::*;
    #[test]
    fn implicit() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        s.submit("prompt.btw", "ask");
        assert!(s.get().files().unwrap().is_empty());
        s.call(
            "prompt.submit",
            json!({"session_id":"s","submission_id":"main","text":"hi"}),
        );
        assert_eq!(s.h.calls[0]["attachments"], json!([f]));
    }
    #[test]
    fn null() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        s.call(
            "prompt.btw",
            json!({"session_id":"s","text":"ask","attachments":null}),
        );
        assert!(s.get().files().unwrap().is_empty());
        assert!(f["path"].is_string());
    }
    #[test]
    fn explicit() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        s.call(
            "prompt.btw",
            json!({"session_id":"s","text":"ask","attachments":[f]}),
        );
        s.call(
            "prompt.submit",
            json!({"session_id":"s","submission_id":"main","text":"hi"}),
        );
        assert_eq!(s.h.calls[0]["attachments"], json!([f]));
    }
    #[test]
    fn one_of_two() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let a = s.upload("wav", "QQ==");
        let j = s.named("prompt.btw", json!([a]));
        assert_ne!(j.files().unwrap()[0], f["path"]);
        assert_eq!(j.message(&native(), &()).unwrap()[1]["type"], "input_audio");
    }
    #[test]
    fn duplicates() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!([f, f]));
        let v = j.files().unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], v[1]);
    }
    #[test]
    fn max() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!(vec![f; 10]));
        assert_eq!(j.files().unwrap().len(), 10);
    }
    #[test]
    fn overflow() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        assert!(s
            .rpc(
                "prompt.btw",
                json!({"session_id":"s","text":"hi","attachments":vec![f;11]})
            )
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn missing() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        std::fs::remove_file(f["path"].as_str().unwrap()).unwrap();
        assert!(s
            .rpc(
                "prompt.btw",
                json!({"session_id":"s","text":"hi","attachments":[f]})
            )
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn modified() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        std::fs::write(f["path"].as_str().unwrap(), b"GIF87a").unwrap();
        assert!(s
            .rpc(
                "prompt.btw",
                json!({"session_id":"s","text":"hi","attachments":[f]})
            )
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn wrong_mime() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let mut v = f;
        v["mime"] = json!("image/png");
        assert!(s
            .rpc(
                "prompt.btw",
                json!({"session_id":"s","text":"hi","attachments":[v]})
            )
            .get("error")
            .is_some());
    }
    #[test]
    fn corrupt_archive() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!([f]));
        std::fs::write(&j.files().unwrap()[0], b"GIF87a").unwrap();
        assert!(j.message(&native(), &()).is_err());
        assert!(j.files().is_err());
    }
    #[test]
    fn removed_archive() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!([f]));
        std::fs::remove_file(&j.files().unwrap()[0]).unwrap();
        assert!(j.message(&native(), &()).is_err());
    }
    #[test]
    fn hardlink() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!([f]));
        std::fs::hard_link(&j.files().unwrap()[0], s.temp.0.join("other")).unwrap();
        assert!(j.message(&native(), &()).is_err());
    }
    #[test]
    fn web() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.btw", json!([f]));
        assert_eq!(
            j.message(&json!({"supports_vision":true}), &()).unwrap()[1]["type"],
            "image_url"
        );
    }
    #[test]
    fn mixed() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let a = s.upload("wav", "QQ==");
        let v = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([a, f, v]));
        let out = j.message(&native(), &Decoder).unwrap();
        assert_eq!(out[1]["type"], "input_audio");
        assert_eq!(out[2]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(out.as_array().unwrap().len(), 5);
    }
    #[test]
    fn host_path() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let path = s.temp.0.join("name.gif");
        std::fs::write(&path, b"GIF87a").unwrap();
        s.t.select_media("s", &path, false).unwrap();
        let j = s.named("prompt.btw", json!([{"path":path,"mime":"image/gif"}]));
        assert_ne!(j.files().unwrap()[0], f["path"]);
        assert_eq!(
            j.message(&native(), &()).unwrap()[1]["image_url"]["url"],
            "data:image/gif;base64,R0lGODdh"
        );
    }
}

mod background_media {
    use super::*;
    #[test]
    fn implicit() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        s.submit("prompt.background", "ask");
        assert!(s.get().files().unwrap().is_empty());
        s.call(
            "prompt.submit",
            json!({"session_id":"s","submission_id":"main","text":"hi"}),
        );
        assert_eq!(s.h.calls[0]["attachments"], json!([f]));
    }
    #[test]
    fn null() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        s.call(
            "prompt.background",
            json!({"session_id":"s","text":"ask","attachments":null}),
        );
        assert!(s.get().files().unwrap().is_empty());
        assert!(f["path"].is_string());
    }
    #[test]
    fn explicit() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        s.call(
            "prompt.background",
            json!({"session_id":"s","text":"ask","attachments":[f]}),
        );
        s.call(
            "prompt.submit",
            json!({"session_id":"s","submission_id":"main","text":"hi"}),
        );
        assert_eq!(s.h.calls[0]["attachments"], json!([f]));
    }
    #[test]
    fn one_of_two() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let a = s.upload("wav", "QQ==");
        let j = s.named("prompt.background", json!([a]));
        assert_ne!(j.files().unwrap()[0], f["path"]);
        assert_eq!(j.message(&native(), &()).unwrap()[1]["type"], "input_audio");
    }
    #[test]
    fn duplicates() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.background", json!([f, f]));
        let v = j.files().unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], v[1]);
    }
    #[test]
    fn max() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.background", json!(vec![f; 10]));
        assert_eq!(j.files().unwrap().len(), 10);
    }
    #[test]
    fn overflow() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        assert!(s
            .rpc(
                "prompt.background",
                json!({"session_id":"s","text":"hi","attachments":vec![f;11]})
            )
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn missing() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        std::fs::remove_file(f["path"].as_str().unwrap()).unwrap();
        assert!(s
            .rpc(
                "prompt.background",
                json!({"session_id":"s","text":"hi","attachments":[f]})
            )
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn modified() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        std::fs::write(f["path"].as_str().unwrap(), b"GIF87a").unwrap();
        assert!(s
            .rpc(
                "prompt.background",
                json!({"session_id":"s","text":"hi","attachments":[f]})
            )
            .get("error")
            .is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn wrong_mime() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let mut v = f;
        v["mime"] = json!("image/png");
        assert!(s
            .rpc(
                "prompt.background",
                json!({"session_id":"s","text":"hi","attachments":[v]})
            )
            .get("error")
            .is_some());
    }
    #[test]
    fn corrupt_archive() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.background", json!([f]));
        std::fs::write(&j.files().unwrap()[0], b"GIF87a").unwrap();
        assert!(j.message(&native(), &()).is_err());
        assert!(j.files().is_err());
    }
    #[test]
    fn removed_archive() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.background", json!([f]));
        std::fs::remove_file(&j.files().unwrap()[0]).unwrap();
        assert!(j.message(&native(), &()).is_err());
    }
    #[test]
    fn hardlink() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.background", json!([f]));
        std::fs::hard_link(&j.files().unwrap()[0], s.temp.0.join("other")).unwrap();
        assert!(j.message(&native(), &()).is_err());
    }
    #[test]
    fn web() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let j = s.named("prompt.background", json!([f]));
        assert_eq!(
            j.message(&json!({"supports_vision":true}), &()).unwrap()[1]["type"],
            "image_url"
        );
    }
    #[test]
    fn mixed() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let a = s.upload("wav", "QQ==");
        let v = s.upload("mp4", "Vg==");
        let j = s.named("prompt.background", json!([a, f, v]));
        let out = j.message(&native(), &Decoder).unwrap();
        assert_eq!(out[1]["type"], "input_audio");
        assert_eq!(out[2]["image_url"]["url"], "data:image/gif;base64,R0lGODlh");
        assert_eq!(out.as_array().unwrap().len(), 5);
    }
    #[test]
    fn host_path() {
        let mut s = Session::new();
        let f = s.upload("", "R0lGODlh");
        let path = s.temp.0.join("name.gif");
        std::fs::write(&path, b"GIF87a").unwrap();
        s.t.select_media("s", &path, false).unwrap();
        let j = s.named(
            "prompt.background",
            json!([{"path":path,"mime":"image/gif"}]),
        );
        assert_ne!(j.files().unwrap()[0], f["path"]);
        assert_eq!(
            j.message(&native(), &()).unwrap()[1]["image_url"]["url"],
            "data:image/gif;base64,R0lGODdh"
        );
    }
}

mod video {
    use super::*;
    #[test]
    fn none() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(0, false)).unwrap();
        assert!(v.as_str().unwrap().contains("video"));
    }
    #[test]
    fn one() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(1, false)).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2);
    }
    #[test]
    fn two() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(2, false)).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 3);
    }
    #[test]
    fn cap() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(32, false)).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 33);
    }
    #[test]
    fn over() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(33, false)).unwrap();
        assert!(v.as_str().unwrap().contains("video"));
    }
    #[test]
    fn bad() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(0, true)).unwrap();
        assert!(v.as_str().unwrap().contains("video"));
    }
    #[test]
    fn partial() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(2, true)).unwrap();
        assert!(v.as_str().unwrap().contains("video"));
    }
    #[test]
    fn bad_last() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        let v = j.message(&native(), &Frames(31, true)).unwrap();
        assert!(v.as_str().unwrap().contains("video"));
    }
    #[test]
    fn disabled() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(
            &j,
            &json!({"api_mode":"codex_app_server","config":{"agent":{"video_input_mode":"native"}}}),
            "video",
        );
    }
    #[test]
    fn no_decoder() {
        let mut s = Session::new();
        let f = s.upload("mp4", "Vg==");
        let j = s.named("prompt.btw", json!([f]));
        note(&j, &native(), "video");
    }
}

mod audio {
    use super::*;
    #[test]
    fn empty() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        assert!(j.message(&native(), &Frames(0, false)).unwrap().is_string());
    }
    #[test]
    fn no_decoder() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        note(&j, &native(), "audio file");
    }
    #[test]
    fn app() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let mut r = native();
        r["api_mode"] = json!("codex_app_server");
        let out = j.message(&r, &Decoder).unwrap();
        assert!(out.is_string());
    }
    #[test]
    fn unknown() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let mut r = native();
        r["api_mode"] = json!("invalid");
        let out = j.message(&r, &Decoder).unwrap();
        assert!(out.is_string());
    }
    #[test]
    fn anthropic() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let mut r = native();
        r["api_mode"] = json!("anthropic_messages");
        let out = j.message(&r, &Decoder).unwrap();
        assert!(out.is_string());
    }
    #[test]
    fn responses() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let mut r = native();
        r["api_mode"] = json!("responses");
        let out = j.message(&r, &Decoder).unwrap();
        assert!(out.is_string());
    }
    #[test]
    fn chat() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let mut r = native();
        r["api_mode"] = json!("chat_completions");
        let out = j.message(&r, &Decoder).unwrap();
        assert!(out.is_array());
    }
    #[test]
    fn codex() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let mut r = native();
        r["api_mode"] = json!("codex_responses");
        let out = j.message(&r, &Decoder).unwrap();
        assert!(out.is_array());
    }
    #[test]
    fn default() {
        let mut s = Session::new();
        let f = s.upload("flac", "QQ==");
        let j = s.named("prompt.background", json!([f]));
        let mut r = native();
        r["api_mode"] = json!("");
        let out = j.message(&r, &Decoder).unwrap();
        assert!(out.is_array());
    }
}

mod btw_references {
    use super::*;
    #[test]
    fn at_start() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "@file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "@file:note");
    }
    #[test]
    fn new_line() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "hello\n@file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "hello\n@file:note");
    }
    #[test]
    fn windows() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "hello\r\n@file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "hello\r\n@file:note");
    }
    #[test]
    fn twice() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "@file:a\n@file:b");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "@file:a\n@file:b");
    }
    #[test]
    fn blank_line() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "\n\n@file:a");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "\n\n@file:a");
    }
    #[test]
    fn unicode() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "質問\n@file:資料");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "質問\n@file:資料");
    }
    #[test]
    fn inline() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "hello @file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "hello @file:note");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "hello @file:note");
    }
    #[test]
    fn leading() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", " @file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), " @file:note");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], " @file:note");
    }
    #[test]
    fn quoted() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "\"@file:hi\"");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "\"@file:hi\"");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "\"@file:hi\"");
    }
    #[test]
    fn case() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "@FILE:hi");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "@FILE:hi");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "@FILE:hi");
    }
    #[test]
    fn literal() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "x@file:test");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "x@file:test");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "x@file:test");
    }
    #[test]
    fn mention() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "@user");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "@user");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "@user");
    }
    #[test]
    fn no_colon() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "@file");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "@file");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "@file");
    }
    #[test]
    fn markdown() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "- @file:hello");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "- @file:hello");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "- @file:hello");
    }
    #[test]
    fn file_url() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "file:///note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "file:///note");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "file:///note");
    }
    #[test]
    fn simple() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.btw", "Q");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "Q");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
        assert_eq!(e["params"]["payload"]["question"], "Q");
    }
}

mod btw_invalid {
    use super::*;
    #[test]
    fn empty() {
        let mut s = Session::new();
        let r = s.rpc("prompt.btw", json!({"session_id":"s","text":""}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn white() {
        let mut s = Session::new();
        let r = s.rpc("prompt.btw", json!({"session_id":"s","text":"\n \t"}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn null() {
        let mut s = Session::new();
        let r = s.rpc("prompt.btw", json!({"session_id":"s","text":null}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn wrong_profile() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","profile":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn wrong_sid() {
        let mut s = Session::new();
        let r = s.rpc("prompt.btw", json!({"session_id":"missing","text":"q"}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn role() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","role":"assistant"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn generation() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","execution_generation":0}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn task() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","task_id":"fake"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn no_ref() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"@file:blocked"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn attachments() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn malformed() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[{}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn map() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":{}}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn missing_mime() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[{"path":"x"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn missing_path() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[{"mime":"image/png"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn extra() {
        let mut s = Session::new();
        let r=s.rpc("prompt.btw",json!({"session_id":"s","text":"q","attachments":[{"path":"x","mime":"image/png","url":"x"}]}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn unsupported() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[{"path":"x","mime":"image/bmp"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn unknown() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[{"path":"x","mime":"image/png"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn remote() {
        let mut s = Session::new();
        let r=s.rpc("prompt.btw",json!({"session_id":"s","text":"q","attachments":[{"path":"https://example.invalid/img","mime":"image/png"}]}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn directory() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[{"path":"../","mime":"audio/wav"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn null_item() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"q","attachments":[null]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn non_text() {
        let mut s = Session::new();
        let r = s.rpc("prompt.btw", json!({"session_id":"s","text":1}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
}

mod background_references {
    use super::*;
    #[test]
    fn at_start() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "@file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn new_line() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "hello\n@file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn windows() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "hello\r\n@file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn twice() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "@file:a\n@file:b");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn blank_line() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "\n\n@file:a");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn unicode() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "質問\n@file:資料");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "private");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 1);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn inline() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "hello @file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "hello @file:note");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn leading() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", " @file:note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), " @file:note");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn quoted() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "\"@file:hi\"");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "\"@file:hi\"");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn case() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "@FILE:hi");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "@FILE:hi");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn literal() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "x@file:test");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "x@file:test");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn mention() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "@user");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "@user");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn no_colon() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "@file");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "@file");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn markdown() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "- @file:hello");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "- @file:hello");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn file_url() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "file:///note");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "file:///note");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
    #[test]
    fn simple() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some("private".into());
        s.submit("prompt.background", "Q");
        let j = s.get();
        assert_eq!(j.message(&native(), &()).unwrap(), "Q");
        assert_eq!(s.policy.0.lock().unwrap().expansions.len(), 0);
        let e = s.finish(j, 1).unwrap().unwrap();
        assert!(!e.to_string().contains("private"));
    }
}

mod background_invalid {
    use super::*;
    #[test]
    fn empty() {
        let mut s = Session::new();
        let r = s.rpc("prompt.background", json!({"session_id":"s","text":""}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn white() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"\n \t"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn null() {
        let mut s = Session::new();
        let r = s.rpc("prompt.background", json!({"session_id":"s","text":null}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn wrong_profile() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","profile":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn wrong_sid() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"missing","text":"q"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn role() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","role":"assistant"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn generation() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","execution_generation":0}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn task() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","task_id":"fake"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn no_ref() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"@file:blocked"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn attachments() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn malformed() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[{}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn map() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":{}}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn missing_mime() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[{"path":"x"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn missing_path() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[{"mime":"image/png"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn extra() {
        let mut s = Session::new();
        let r=s.rpc("prompt.background",json!({"session_id":"s","text":"q","attachments":[{"path":"x","mime":"image/png","url":"x"}]}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn unsupported() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[{"path":"x","mime":"image/bmp"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn unknown() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[{"path":"x","mime":"image/png"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn remote() {
        let mut s = Session::new();
        let r=s.rpc("prompt.background",json!({"session_id":"s","text":"q","attachments":[{"path":"https://example.invalid/img","mime":"image/png"}]}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn directory() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[{"path":"../","mime":"audio/wav"}]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn null_item() {
        let mut s = Session::new();
        let r = s.rpc(
            "prompt.background",
            json!({"session_id":"s","text":"q","attachments":[null]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn non_text() {
        let mut s = Session::new();
        let r = s.rpc("prompt.background", json!({"session_id":"s","text":1}));
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
        assert!(s.h.calls.is_empty());
    }
}

mod history {
    use super::*;
    #[test]
    fn snapshot() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().history = vec![json!({"role":"user","content":"first"})];
        s.submit("prompt.btw", "Q");
        s.policy.0.lock().unwrap().history.clear();
        let j = s.get();
        assert_eq!(j.transcript(), "USER: first");
        assert_eq!(j.history().len(), 1);
        assert!(j.fork_history().is_empty());
    }
    #[test]
    fn background() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().history = vec![json!({"role":"user","content":"secret"})];
        s.submit("prompt.background", "Q");
        let j = s.get();
        assert!(j.history().is_empty());
        assert_eq!(j.transcript(), "(no prior conversation)");
    }
    #[test]
    fn failed() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().fail_history = true;
        assert_eq!(
            s.rpc("prompt.btw", json!({"session_id":"s","text":"Q"}))["error"]["message"],
            "history_unavailable"
        );
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn skip() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().fail_history = true;
        s.submit("prompt.background", "Q");
        assert!(s.get().history().is_empty());
    }
    #[test]
    fn trim() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().history = vec![
            json!({"role":"assistant","content":"finished"}),
            json!({"role":"user","content":"latest"}),
            json!({"role":"assistant","tool_calls":[{"function":{"name":"read"}}]}),
        ];
        s.submit("prompt.btw", "Q");
        let j = s.get();
        assert_eq!(j.fork_history().len(), 1);
        assert_eq!(j.history().len(), 3);
        assert!(j.transcript().contains("called tools: read"));
    }
    #[test]
    fn hidden() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().history = vec![
            json!({"role":"system","content":"hidden"}),
            json!({"role":"assistant","content":[{"text":"answer"}]}),
        ];
        s.submit("prompt.btw", "Q");
        assert_eq!(s.get().transcript(), "ASSISTANT: answer");
    }
    #[test]
    fn bounded() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().history =
            vec![json!({"role":"user","content":"界".repeat(3000)}); 20];
        s.submit("prompt.btw", "Q");
        let j = s.get();
        let t = j.transcript();
        assert!(t.starts_with("[...older conversation omitted...]"));
        assert!(t.chars().count() <= 24000);
    }
    #[test]
    fn blocked() {
        let mut s = Session::new();
        s.policy.0.lock().unwrap().expanded = Some(" ".into());
        let r = s.rpc("prompt.btw", json!({"session_id":"s","text":"@file:test"}));
        assert!(r.get("error").is_some());
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn multi() {
        let mut s = Session::new();
        s.submit("prompt.btw", "A");
        s.policy
            .0
            .lock()
            .unwrap()
            .history
            .push(json!({"role":"user","content":"later"}));
        s.submit("prompt.btw", "B");
        assert!(s.get().history().is_empty());
        assert_eq!(s.get().history().len(), 1);
    }
}

mod capture_limit {
    use super::*;
    #[test]
    fn short() {
        let mut s = Session::limited(5, 1);
        let f = s.upload("", "R0lGODlh");
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"Q","attachments":vec![f;1]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn exact() {
        let mut s = Session::limited(6, 1);
        let f = s.upload("", "R0lGODlh");
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"Q","attachments":vec![f;1]}),
        );
        assert!(r.get("result").is_some(), "{r}");
        assert_eq!(s.workers(), 1);
    }
    #[test]
    fn larger() {
        let mut s = Session::limited(7, 1);
        let f = s.upload("", "R0lGODlh");
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"Q","attachments":vec![f;1]}),
        );
        assert!(r.get("result").is_some(), "{r}");
        assert_eq!(s.workers(), 1);
    }
    #[test]
    fn aggregate() {
        let mut s = Session::limited(11, 1);
        let f = s.upload("", "R0lGODlh");
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"Q","attachments":vec![f;2]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn aggregate_exact() {
        let mut s = Session::limited(12, 1);
        let f = s.upload("", "R0lGODlh");
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"Q","attachments":vec![f;2]}),
        );
        assert!(r.get("result").is_some(), "{r}");
        assert_eq!(s.workers(), 1);
    }
    #[test]
    fn many() {
        let mut s = Session::limited(59, 1);
        let f = s.upload("", "R0lGODlh");
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"Q","attachments":vec![f;10]}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert_eq!(s.workers(), 0);
    }
    #[test]
    fn many_exact() {
        let mut s = Session::limited(60, 1);
        let f = s.upload("", "R0lGODlh");
        let r = s.rpc(
            "prompt.btw",
            json!({"session_id":"s","text":"Q","attachments":vec![f;10]}),
        );
        assert!(r.get("result").is_some(), "{r}");
        assert_eq!(s.workers(), 1);
    }
}
