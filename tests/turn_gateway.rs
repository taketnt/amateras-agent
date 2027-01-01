#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    gateway::session_contract::{ExecutionState, SessionHandle, SessionRef},
    tui_gateway::method_ctx::{TurnOwner, TurnView, WithTurn},
};
use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_controls::{AuthorityConnection, ControlResult},
    },
    tui_gateway::{contracts::base::PROTOCOL, method_ctx::Handler, session_transports::Transport},
};
use serde_json::{json, Value};
use temp::Temp;

fn grant(scope: &str) -> Grant {
    Grant {
        subject: "owner".into(),
        profile_id: "work".into(),
        instance_id: "inst".into(),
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
        !self.revoked && sid == "s"
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, p: &Value) -> ControlResult {
        if name == "session.resume" {
            return Ok(
                json!({"session_id":"s","stored_session_id":"s","messages":[],"message_count":0,"running":false,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":0,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
            );
        }

        if name == "prompt.receipt" {
            self.calls.push(p.clone());
            return Ok(receipt());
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

use amateras_agent::{
    approval::yolo::SessionFlags,
    gateway::{session_busy_controls::*, session_queue_hold::QueueHold},
};
#[derive(Default)]
struct Driver {
    snapshots: std::cell::Cell<usize>,
    mode: &'static str,
    events: Vec<Value>,
    files: Vec<Value>,
    messages: Vec<Value>,
    stops: Vec<i64>,
    pauses: Vec<f64>,
    joined: usize,
    persisted: Vec<bool>,
}
impl TurnOwner for Driver {
    fn view(&self, sid: &str) -> ControlResult<TurnView> {
        assert_eq!(sid, "s");
        let count = self.snapshots.get();
        self.snapshots.set(count + 1);
        let mut r = QueueSnapshot {
            handle: SessionHandle {
                session_ref: SessionRef {
                    profile_id: "work".into(),
                    session_id: "s".into(),
                },
                instance_id: "inst".into(),
                authority_epoch: 4,
                revision: 9,
                execution_generation: 3,
                execution_state: ExecutionState::Running,
            },
            stops: 5,
            running: Some("live".into()),
        };
        match self.mode {
            "stop" if count > 0 => r.stops += 1,
            "generation" if count > 0 => r.handle.execution_generation += 1,
            "switch" if count > 0 => r.running = Some("new".into()),
            "instance" if count > 0 => r.handle.instance_id = "second".into(),
            "ended" if count > 0 => r.handle.execution_state = ExecutionState::Idle,
            "gone_idle" | "returned" => r.handle.execution_state = ExecutionState::Idle,
            "unknown" => r.handle.execution_state = ExecutionState::Unknown,
            "waiting" => r.handle.execution_state = ExecutionState::Waiting,
            "terminal" => r.handle.execution_state = ExecutionState::Terminal,
            "idle" => {
                r.running = None;
                r.handle.execution_generation = 0;
            }
            "wrong_session" => r.handle.session_ref.session_id = "other".into(),
            "wrong_profile" => r.handle.session_ref.profile_id = "other".into(),
            "epoch" => r.handle.authority_epoch = 5,
            "offline" => return Err(AuthorityRefusal::new("offline")),
            "invalid" => r.handle.execution_generation = u64::MAX,
            "missing" => r.handle.instance_id.clear(),
            _ => (),
        }

        let receiver = match self.mode {
            "building" => ReceiverState::Building,
            "gone" => ReceiverState::Gone,
            "managed" => ReceiverState::Managed,
            _ => ReceiverState::Live,
        };
        Ok(TurnView {
            snapshot: r,
            receiver,
            goal_active: self.mode != "no_goal",
            returned_generation: (self.mode == "returned").then_some(3),
        })
    }
    fn interrupt(&mut self, t: &RunningTurn<'_>) -> ControlResult<bool> {
        assert_eq!((t.sid, t.epoch), ("s", 4));
        self.stops.push(t.generation);
        if self.mode == "busy" {
            return Err(AuthorityRefusal::new("busy"));
        }
        Ok(!matches!(self.mode, "gone_idle" | "unstopped"))
    }
    fn deliver(
        &mut self,
        t: &RunningTurn<'_>,
        verb: &str,
        content: &str,
        yield_goal: bool,
    ) -> ControlResult<Delivery> {
        assert_eq!((t.sid, t.epoch, t.generation), ("s", 4, 3));
        self.messages
            .push(json!({"verb":verb,"text":content,"yield":yield_goal}));
        match self.mode {
            "ambiguous" => Ok(Delivery::Unconfirmed),
            "rejected" => Ok(Delivery::Rejected),
            "error" => Err(AuthorityRefusal::new("lost")),
            "unnamed" => Ok(Delivery::Accepted(None)),
            _ => Ok(Delivery::Accepted(Some("token".into()))),
        }
    }
    fn person_joined(&mut self, t: &RunningTurn<'_>) {
        assert_eq!(t.generation, 3);
        self.joined += 1
    }
    fn pause_goal(&mut self, sid: &str, now: f64) -> ControlResult<()> {
        assert_eq!(sid, "s");
        self.pauses.push(now);
        Ok(())
    }
    fn persist_flag(&mut self, route: &str, v: bool) -> ControlResult<()> {
        assert_eq!(route, "route");
        if self.mode == "readonly" {
            return Err(AuthorityRefusal::new("storage_unavailable"));
        }
        self.persisted.push(v);
        Ok(())
    }
    fn config_changed(&mut self, sid: &str, v: &Value) {
        assert_eq!(sid, "s");
        self.events.push(v.clone())
    }
    fn dismiss_suggestions(&mut self, _: &RunningTurn<'_>) -> ControlResult<bool> {
        Ok(self.mode == "dismiss")
    }
    fn typed_voice_stop(&mut self, _: &str, s: &str) -> ControlResult<bool> {
        Ok(self.mode == "voice" && s == "end")
    }
    fn retain_media(&mut self, _: &RunningTurn<'_>, files: &Value) -> ControlResult<()> {
        if self.mode == "unavailable" {
            return Err(AuthorityRefusal::new("media_unavailable"));
        }
        self.files.push(files.clone());
        Ok(())
    }
}
const STEER: &str = "session.steer";
const REDIRECT: &str = "session.redirect";
const STOP: &str = "session.interrupt";
const GET: &str = "config.get";
const SET: &str = "config.set";
fn msg() -> Value {
    json!({"session_id":"s","execution_generation":3,"text":"  続けて  "})
}
fn stop() -> Value {
    json!({"session_id":"s","execution_generation":3,"hold_queue":true})
}
fn get(key: &str) -> Value {
    json!({"session_id":"s","key":key})
}
fn set(key: &str, v: Value) -> Value {
    json!({"session_id":"s","key":key,"value":v})
}
fn turn() -> RunningTurn<'static> {
    RunningTurn {
        sid: "s",
        epoch: 4,
        generation: 3,
        managed: false,
        goal_active: true,
    }
}
struct Test {
    db: rusqlite::Connection,
    t: Transport,
    h: Owner,
    d: Driver,
    temp: Temp,
    transfers: SteerTransfers,
    limit: u64,
    flags: SessionFlags,
    hold: QueueHold,
    latched: LatchedSteers,
    config: BusyConfig,
    now: f64,
    profile: &'static str,
}
impl Test {
    fn new() -> Self {
        let db = database();
        original(&db);
        running(&db);
        let temp = Temp::new();
        let (t, h) = setup(&temp);
        Self {
            db,
            t,
            h,
            d: Driver::default(),
            temp,
            transfers: SteerTransfers::new(),
            limit: 128,
            flags: SessionFlags::default(),
            hold: QueueHold::default(),
            latched: LatchedSteers::default(),
            config: BusyConfig::new("s", "route", "tui", "", false),
            now: 25.5,
            profile: "work",
        }
    }
    fn call(&mut self, m: &str, p: Value) -> Value {
        let repo = SQLiteAdmissionRepository::new(&self.db);
        let cache = self.temp.0.join("cache");
        let retained = self.temp.0.join("retained");
        let mut host = WithTurn {
            host: &mut self.h,
            owner: &mut self.d,
            profile: self.profile,
            epoch: 4,
            config: &mut self.config,
            flags: &mut self.flags,
            repo: &repo,
            hold: &mut self.hold,
            latched: &mut self.latched,
            transfers: &self.transfers,
            now: self.now,
            capture: (self.limit != 99).then_some(AttachmentCapture {
                retained: &retained,
                staging: &cache,
                byte_limit: self.limit,
            }),
        };
        let r = self
            .t
            .receive(
                &mut host,
                &json!({"jsonrpc":"2.0","id":7,"method":m,"params":p}).to_string(),
                0,
            )
            .unwrap();
        assert_eq!(r["id"], 7);
        r
    }
    fn pass(&mut self, m: &str, p: Value) -> Value {
        let r = self.call(m, p);
        assert!(r.get("result").is_some(), "{r}");
        r["result"].clone()
    }
    fn fail(&mut self, m: &str, p: Value) {
        let r = self.call(m, p);
        assert!(r.get("error").is_some(), "{r}");
        assert!(self.d.events.is_empty());
        assert!(self.d.messages.is_empty());
        assert_eq!(self.d.joined, 0)
    }
    fn upload(&mut self) -> Value {
        let r = self.pass(
            "image.attach_bytes",
            json!({"session_id":"s","data":"R0lGODlh","ext":""}),
        );
        json!({"path":r["path"],"mime":r["mime"]})
    }
    fn media(&mut self) -> Value {
        let f = self.upload();
        let mut p = msg();
        p["attachments"] = json!([f]);
        p
    }
}

mod steer_guard {
    use super::*;
    #[test]
    fn wrong_session_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_session";
        x.fail(STEER, msg());
    }
    #[test]
    fn wrong_profile_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_profile";
        x.fail(STEER, msg());
    }
    #[test]
    fn epoch_view() {
        let mut x = Test::new();
        x.d.mode = "epoch";
        x.fail(STEER, msg());
    }
    #[test]
    fn invalid_view() {
        let mut x = Test::new();
        x.d.mode = "invalid";
        x.fail(STEER, msg());
    }
    #[test]
    fn missing_view() {
        let mut x = Test::new();
        x.d.mode = "missing";
        x.fail(STEER, msg());
    }
    #[test]
    fn offline_view() {
        let mut x = Test::new();
        x.d.mode = "offline";
        x.fail(STEER, msg());
    }
    #[test]
    fn managed_view() {
        let mut x = Test::new();
        x.d.mode = "managed";
        x.fail(STEER, msg());
    }
    #[test]
    fn idle_view() {
        let mut x = Test::new();
        x.d.mode = "idle";
        x.fail(STEER, msg());
    }
    #[test]
    fn gone_idle_view() {
        let mut x = Test::new();
        x.d.mode = "gone_idle";
        x.fail(STEER, msg());
    }
    #[test]
    fn unknown_view() {
        let mut x = Test::new();
        x.d.mode = "unknown";
        x.fail(STEER, msg());
    }
    #[test]
    fn waiting_view() {
        let mut x = Test::new();
        x.d.mode = "waiting";
        x.fail(STEER, msg());
    }
    #[test]
    fn terminal_view() {
        let mut x = Test::new();
        x.d.mode = "terminal";
        x.fail(STEER, msg());
    }
    #[test]
    fn stop_view() {
        let mut x = Test::new();
        x.d.mode = "stop";
        x.fail(STEER, msg());
    }
    #[test]
    fn generation_view() {
        let mut x = Test::new();
        x.d.mode = "generation";
        x.fail(STEER, msg());
    }
    #[test]
    fn instance_view() {
        let mut x = Test::new();
        x.d.mode = "instance";
        x.fail(STEER, msg());
    }
    #[test]
    fn ended_view() {
        let mut x = Test::new();
        x.d.mode = "ended";
        x.fail(STEER, msg());
    }
    #[test]
    fn switch_view() {
        let mut x = Test::new();
        x.d.mode = "switch";
        x.fail(STEER, msg());
    }
    #[test]
    fn profile() {
        let mut x = Test::new();
        x.profile = "other";
        x.fail(STEER, msg());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(STEER, msg());
    }
    #[test]
    fn closed() {
        let mut x = Test::new();
        x.t.close();
        x.fail(STEER, msg());
    }
    #[test]
    fn clock() {
        let mut x = Test::new();
        x.now = f64::NAN;
        x.fail(STEER, msg());
    }
    #[test]
    fn draining() {
        let mut x = Test::new();
        x.t.draining(true);
        x.fail(STEER, msg());
    }
    #[test]
    fn other() {
        let mut x = Test::new();
        let mut p = msg();
        p["session_id"] = json!("other");
        x.fail(STEER, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = msg();
        p["session_id"] = json!("");
        x.fail(STEER, p);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::new();
        let mut p = msg();
        p["session_id"] = json!(true);
        x.fail(STEER, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = msg();
        p["user_id"] = json!("owner");
        x.fail(STEER, p);
    }
    #[test]
    fn stale_profile() {
        let mut x = Test::new();
        let mut p = msg();
        p["profile"] = json!("other");
        x.fail(STEER, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = msg();
        p["authority_epoch"] = json!(4);
        x.fail(STEER, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(0);
        x.fail(STEER, p);
    }
    #[test]
    fn negative() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(-1);
        x.fail(STEER, p);
    }
    #[test]
    fn old() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(2);
        x.fail(STEER, p);
    }
    #[test]
    fn later() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(4);
        x.fail(STEER, p);
    }
    #[test]
    fn flag() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(true);
        x.fail(STEER, p);
    }
    #[test]
    fn nil() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(null);
        x.fail(STEER, p);
    }
    #[test]
    fn float() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(3.4);
        x.fail(STEER, p);
    }
    #[test]
    fn text_generation() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!("3");
        x.fail(STEER, p);
    }
    #[test]
    fn empty_text() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!("");
        x.fail(STEER, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!("  ");
        x.fail(STEER, p);
    }
    #[test]
    fn number() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!(2);
        x.fail(STEER, p);
    }
    #[test]
    fn nil_text() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!(null);
        x.fail(STEER, p);
    }
    #[test]
    fn wrong_aside() {
        let mut x = Test::new();
        let mut p = msg();
        p["voice_aside"] = json!({});
        x.fail(STEER, p);
    }
    #[test]
    fn empty_files() {
        let mut x = Test::new();
        let mut p = msg();
        p["attachments"] = json!([]);
        x.fail(STEER, p);
    }
}

mod redirect_guard {
    use super::*;
    #[test]
    fn wrong_session_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_session";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn wrong_profile_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_profile";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn epoch_view() {
        let mut x = Test::new();
        x.d.mode = "epoch";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn invalid_view() {
        let mut x = Test::new();
        x.d.mode = "invalid";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn missing_view() {
        let mut x = Test::new();
        x.d.mode = "missing";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn offline_view() {
        let mut x = Test::new();
        x.d.mode = "offline";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn managed_view() {
        let mut x = Test::new();
        x.d.mode = "managed";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn idle_view() {
        let mut x = Test::new();
        x.d.mode = "idle";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn gone_idle_view() {
        let mut x = Test::new();
        x.d.mode = "gone_idle";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn unknown_view() {
        let mut x = Test::new();
        x.d.mode = "unknown";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn waiting_view() {
        let mut x = Test::new();
        x.d.mode = "waiting";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn terminal_view() {
        let mut x = Test::new();
        x.d.mode = "terminal";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn stop_view() {
        let mut x = Test::new();
        x.d.mode = "stop";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn generation_view() {
        let mut x = Test::new();
        x.d.mode = "generation";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn instance_view() {
        let mut x = Test::new();
        x.d.mode = "instance";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn ended_view() {
        let mut x = Test::new();
        x.d.mode = "ended";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn switch_view() {
        let mut x = Test::new();
        x.d.mode = "switch";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn profile() {
        let mut x = Test::new();
        x.profile = "other";
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn closed() {
        let mut x = Test::new();
        x.t.close();
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn clock() {
        let mut x = Test::new();
        x.now = f64::NAN;
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn draining() {
        let mut x = Test::new();
        x.t.draining(true);
        x.fail(REDIRECT, msg());
    }
    #[test]
    fn other() {
        let mut x = Test::new();
        let mut p = msg();
        p["session_id"] = json!("other");
        x.fail(REDIRECT, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = msg();
        p["session_id"] = json!("");
        x.fail(REDIRECT, p);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::new();
        let mut p = msg();
        p["session_id"] = json!(true);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = msg();
        p["user_id"] = json!("owner");
        x.fail(REDIRECT, p);
    }
    #[test]
    fn stale_profile() {
        let mut x = Test::new();
        let mut p = msg();
        p["profile"] = json!("other");
        x.fail(REDIRECT, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = msg();
        p["authority_epoch"] = json!(4);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(0);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn negative() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(-1);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn old() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(2);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn later() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(4);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn flag() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(true);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn nil() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(null);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn float() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!(3.4);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn text_generation() {
        let mut x = Test::new();
        let mut p = msg();
        p["execution_generation"] = json!("3");
        x.fail(REDIRECT, p);
    }
    #[test]
    fn empty_text() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!("");
        x.fail(REDIRECT, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!("  ");
        x.fail(REDIRECT, p);
    }
    #[test]
    fn number() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!(2);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn nil_text() {
        let mut x = Test::new();
        let mut p = msg();
        p["text"] = json!(null);
        x.fail(REDIRECT, p);
    }
    #[test]
    fn wrong_aside() {
        let mut x = Test::new();
        let mut p = msg();
        p["voice_aside"] = json!({});
        x.fail(REDIRECT, p);
    }
    #[test]
    fn empty_files() {
        let mut x = Test::new();
        let mut p = msg();
        p["attachments"] = json!([]);
        x.fail(REDIRECT, p);
    }
}

mod interrupt_guard {
    use super::*;
    #[test]
    fn wrong_session_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_session";
        x.fail(STOP, stop());
    }
    #[test]
    fn wrong_profile_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_profile";
        x.fail(STOP, stop());
    }
    #[test]
    fn epoch_view() {
        let mut x = Test::new();
        x.d.mode = "epoch";
        x.fail(STOP, stop());
    }
    #[test]
    fn invalid_view() {
        let mut x = Test::new();
        x.d.mode = "invalid";
        x.fail(STOP, stop());
    }
    #[test]
    fn missing_view() {
        let mut x = Test::new();
        x.d.mode = "missing";
        x.fail(STOP, stop());
    }
    #[test]
    fn offline_view() {
        let mut x = Test::new();
        x.d.mode = "offline";
        x.fail(STOP, stop());
    }
    #[test]
    fn profile() {
        let mut x = Test::new();
        x.profile = "other";
        x.fail(STOP, stop());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(STOP, stop());
    }
    #[test]
    fn closed() {
        let mut x = Test::new();
        x.t.close();
        x.fail(STOP, stop());
    }
    #[test]
    fn clock() {
        let mut x = Test::new();
        x.now = f64::NAN;
        x.fail(STOP, stop());
    }
    #[test]
    fn draining() {
        let mut x = Test::new();
        x.t.draining(true);
        x.fail(STOP, stop());
    }
    #[test]
    fn other() {
        let mut x = Test::new();
        let mut p = stop();
        p["session_id"] = json!("other");
        x.fail(STOP, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = stop();
        p["session_id"] = json!("");
        x.fail(STOP, p);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::new();
        let mut p = stop();
        p["session_id"] = json!(true);
        x.fail(STOP, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = stop();
        p["user_id"] = json!("owner");
        x.fail(STOP, p);
    }
    #[test]
    fn stale_profile() {
        let mut x = Test::new();
        let mut p = stop();
        p["profile"] = json!("other");
        x.fail(STOP, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = stop();
        p["authority_epoch"] = json!(4);
        x.fail(STOP, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!(0);
        x.fail(STOP, p);
    }
    #[test]
    fn negative() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!(-1);
        x.fail(STOP, p);
    }
    #[test]
    fn old() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!(2);
        x.fail(STOP, p);
    }
    #[test]
    fn later() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!(4);
        x.fail(STOP, p);
    }
    #[test]
    fn flag() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!(true);
        x.fail(STOP, p);
    }
    #[test]
    fn nil() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!(null);
        x.fail(STOP, p);
    }
    #[test]
    fn float() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!(3.4);
        x.fail(STOP, p);
    }
    #[test]
    fn text_generation() {
        let mut x = Test::new();
        let mut p = stop();
        p["execution_generation"] = json!("3");
        x.fail(STOP, p);
    }
}

mod read_guard {
    use super::*;
    #[test]
    fn wrong_session_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_session";
        x.fail(GET, get("busy"));
    }
    #[test]
    fn wrong_profile_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_profile";
        x.fail(GET, get("busy"));
    }
    #[test]
    fn epoch_view() {
        let mut x = Test::new();
        x.d.mode = "epoch";
        x.fail(GET, get("busy"));
    }
    #[test]
    fn invalid_view() {
        let mut x = Test::new();
        x.d.mode = "invalid";
        x.fail(GET, get("busy"));
    }
    #[test]
    fn missing_view() {
        let mut x = Test::new();
        x.d.mode = "missing";
        x.fail(GET, get("busy"));
    }
    #[test]
    fn offline_view() {
        let mut x = Test::new();
        x.d.mode = "offline";
        x.fail(GET, get("busy"));
    }
    #[test]
    fn profile() {
        let mut x = Test::new();
        x.profile = "other";
        x.fail(GET, get("busy"));
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(GET, get("busy"));
    }
    #[test]
    fn closed() {
        let mut x = Test::new();
        x.t.close();
        x.fail(GET, get("busy"));
    }
    #[test]
    fn clock() {
        let mut x = Test::new();
        x.now = f64::NAN;
        x.fail(GET, get("busy"));
    }
    #[test]
    fn other() {
        let mut x = Test::new();
        let mut p = get("busy");
        p["session_id"] = json!("other");
        x.fail(GET, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = get("busy");
        p["session_id"] = json!("");
        x.fail(GET, p);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::new();
        let mut p = get("busy");
        p["session_id"] = json!(true);
        x.fail(GET, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = get("busy");
        p["user_id"] = json!("owner");
        x.fail(GET, p);
    }
    #[test]
    fn stale_profile() {
        let mut x = Test::new();
        let mut p = get("busy");
        p["profile"] = json!("other");
        x.fail(GET, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = get("busy");
        p["authority_epoch"] = json!(4);
        x.fail(GET, p);
    }
}

mod write_guard {
    use super::*;
    #[test]
    fn wrong_session_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_session";
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn wrong_profile_view() {
        let mut x = Test::new();
        x.d.mode = "wrong_profile";
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn epoch_view() {
        let mut x = Test::new();
        x.d.mode = "epoch";
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn invalid_view() {
        let mut x = Test::new();
        x.d.mode = "invalid";
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn missing_view() {
        let mut x = Test::new();
        x.d.mode = "missing";
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn offline_view() {
        let mut x = Test::new();
        x.d.mode = "offline";
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn profile() {
        let mut x = Test::new();
        x.profile = "other";
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn closed() {
        let mut x = Test::new();
        x.t.close();
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn clock() {
        let mut x = Test::new();
        x.now = f64::NAN;
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn draining() {
        let mut x = Test::new();
        x.t.draining(true);
        x.fail(SET, set("busy", json!("steer")));
    }
    #[test]
    fn other() {
        let mut x = Test::new();
        let mut p = set("busy", json!("steer"));
        p["session_id"] = json!("other");
        x.fail(SET, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = set("busy", json!("steer"));
        p["session_id"] = json!("");
        x.fail(SET, p);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::new();
        let mut p = set("busy", json!("steer"));
        p["session_id"] = json!(true);
        x.fail(SET, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = set("busy", json!("steer"));
        p["user_id"] = json!("owner");
        x.fail(SET, p);
    }
    #[test]
    fn stale_profile() {
        let mut x = Test::new();
        let mut p = set("busy", json!("steer"));
        p["profile"] = json!("other");
        x.fail(SET, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = set("busy", json!("steer"));
        p["authority_epoch"] = json!(4);
        x.fail(SET, p);
    }
}

mod steer {
    use super::*;
    #[test]
    fn status() {
        let mut x = Test::new();
        assert_eq!(x.pass(STEER, msg())["status"], "queued");
    }
    #[test]
    fn named() {
        let mut x = Test::new();
        assert_eq!(x.pass(STEER, msg())["submission_id"], "token");
    }
    #[test]
    fn unnamed() {
        let mut x = Test::new();
        x.d.mode = "unnamed";
        assert!(x.pass(STEER, msg()).get("submission_id").is_none());
    }
    #[test]
    fn verb() {
        let mut x = Test::new();
        x.pass(STEER, msg());
        assert_eq!(x.d.messages[0]["verb"], "steer");
    }
    #[test]
    fn yield_goal() {
        let mut x = Test::new();
        x.pass(STEER, msg());
        assert_eq!(x.d.messages[0]["yield"], true);
    }
    #[test]
    fn no_goal() {
        let mut x = Test::new();
        x.d.mode = "no_goal";
        x.pass(STEER, msg());
        assert_eq!(x.d.messages[0]["yield"], false);
    }
    #[test]
    fn text() {
        let mut x = Test::new();
        let v = x.pass(STEER, msg());
        assert_eq!(v["text"], "  続けて  ");
        assert_eq!(x.d.messages[0]["text"], v["text"]);
    }
    #[test]
    fn identity() {
        let mut x = Test::new();
        let v = x.pass(STEER, msg());
        assert_eq!(v["authority_epoch"], 4);
        assert_eq!(v["execution_generation"], 3);
    }
    #[test]
    fn joined() {
        let mut x = Test::new();
        x.pass(STEER, msg());
        assert_eq!(x.d.joined, 1);
        assert_eq!(x.d.pauses, [25.5]);
    }
    #[test]
    fn ambiguous() {
        let mut x = Test::new();
        x.d.mode = "ambiguous";
        let v = x.pass(STEER, msg());
        assert_eq!(v["status"], "rejected");
        assert!(v.get("delivered").is_none());
        assert_eq!(x.d.joined, 0);
    }
    #[test]
    fn error() {
        let mut x = Test::new();
        x.d.mode = "error";
        assert!(x.call(STEER, msg()).get("error").is_some());
        assert_eq!(x.d.messages.len(), 1);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn dismiss() {
        let mut x = Test::new();
        x.d.mode = "dismiss";
        let r = x.pass(STEER, msg());
        assert_eq!(r["delivered"], false);
        assert_eq!(x.d.messages.len(), 0);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn gone() {
        let mut x = Test::new();
        x.d.mode = "gone";
        let r = x.pass(STEER, msg());
        assert_eq!(r["delivered"], false);
        assert_eq!(x.d.messages.len(), 0);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn rejected() {
        let mut x = Test::new();
        x.d.mode = "rejected";
        let r = x.pass(STEER, msg());
        assert_eq!(r["delivered"], false);
        assert_eq!(x.d.messages.len(), 1);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn voice() {
        let mut x = Test::new();
        x.d.mode = "voice";
        let mut p = msg();
        p["text"] = json!("end");
        p["execution_generation"] = json!(2);
        assert_eq!(x.pass(STEER, p), json!({"voice_stopped":true}));
        assert!(x.d.messages.is_empty());
    }
    #[test]
    fn building() {
        let mut x = Test::new();
        x.d.mode = "building";
        let r = x.pass(STEER, msg());
        assert_eq!(r["status"], "queued");
        assert_eq!(
            x.latched
                .adopt(&turn(), |v| {
                    assert_eq!(v, "  続けて  ");
                    Ok(())
                })
                .unwrap(),
            1
        );
        assert_eq!(x.d.joined, 1);
    }
}

mod redirect {
    use super::*;
    #[test]
    fn status() {
        let mut x = Test::new();
        assert_eq!(x.pass(REDIRECT, msg())["status"], "redirected");
    }
    #[test]
    fn named() {
        let mut x = Test::new();
        assert_eq!(x.pass(REDIRECT, msg())["submission_id"], "token");
    }
    #[test]
    fn unnamed() {
        let mut x = Test::new();
        x.d.mode = "unnamed";
        assert!(x.pass(REDIRECT, msg()).get("submission_id").is_none());
    }
    #[test]
    fn verb() {
        let mut x = Test::new();
        x.pass(REDIRECT, msg());
        assert_eq!(x.d.messages[0]["verb"], "redirect");
    }
    #[test]
    fn yield_goal() {
        let mut x = Test::new();
        x.pass(REDIRECT, msg());
        assert_eq!(x.d.messages[0]["yield"], false);
    }
    #[test]
    fn no_goal() {
        let mut x = Test::new();
        x.d.mode = "no_goal";
        x.pass(REDIRECT, msg());
        assert_eq!(x.d.messages[0]["yield"], false);
    }
    #[test]
    fn text() {
        let mut x = Test::new();
        let v = x.pass(REDIRECT, msg());
        assert_eq!(v["text"], "  続けて  ");
        assert_eq!(x.d.messages[0]["text"], v["text"]);
    }
    #[test]
    fn identity() {
        let mut x = Test::new();
        let v = x.pass(REDIRECT, msg());
        assert_eq!(v["authority_epoch"], 4);
        assert_eq!(v["execution_generation"], 3);
    }
    #[test]
    fn joined() {
        let mut x = Test::new();
        x.pass(REDIRECT, msg());
        assert_eq!(x.d.joined, 1);
        assert_eq!(x.d.pauses, [25.5]);
    }
    #[test]
    fn ambiguous() {
        let mut x = Test::new();
        x.d.mode = "ambiguous";
        let v = x.pass(REDIRECT, msg());
        assert_eq!(v["status"], "rejected");
        assert!(v.get("delivered").is_none());
        assert_eq!(x.d.joined, 0);
    }
    #[test]
    fn error() {
        let mut x = Test::new();
        x.d.mode = "error";
        assert!(x.call(REDIRECT, msg()).get("error").is_some());
        assert_eq!(x.d.messages.len(), 1);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn dismiss() {
        let mut x = Test::new();
        x.d.mode = "dismiss";
        let r = x.pass(REDIRECT, msg());
        assert_eq!(r["delivered"], false);
        assert_eq!(x.d.messages.len(), 0);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn gone() {
        let mut x = Test::new();
        x.d.mode = "gone";
        let r = x.pass(REDIRECT, msg());
        assert_eq!(r["delivered"], false);
        assert_eq!(x.d.messages.len(), 0);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn rejected() {
        let mut x = Test::new();
        x.d.mode = "rejected";
        let r = x.pass(REDIRECT, msg());
        assert_eq!(r["delivered"], false);
        assert_eq!(x.d.messages.len(), 1);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn voice() {
        let mut x = Test::new();
        x.d.mode = "voice";
        let mut p = msg();
        p["text"] = json!("end");
        p["execution_generation"] = json!(2);
        assert_eq!(x.pass(REDIRECT, p), json!({"voice_stopped":true}));
        assert!(x.d.messages.is_empty());
    }
    #[test]
    fn building() {
        let mut x = Test::new();
        x.d.mode = "building";
        assert_eq!(x.pass(REDIRECT, msg())["delivered"], false);
        assert_eq!(x.latched.discard(&turn()), 0);
    }
}

mod interrupt {
    use super::*;
    #[test]
    fn stop_event() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert_eq!(x.d.stops, [3]);
    }
    #[test]
    fn queue() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        assert_eq!(x.hold.stops(), 1);
    }
    #[test]
    fn durable() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        let repo = SQLiteAdmissionRepository::new(&x.db);
        assert!(repo.queue_hold("s").unwrap().contains("input-a"));
    }
    #[test]
    fn stored() {
        let mut x = Test::new();
        assert!(x.pass(STOP, stop()).get("hold_stored").is_none());
    }
    #[test]
    fn failed_store() {
        let mut x = Test::new();
        x.db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert_eq!(x.pass(STOP, stop())["hold_stored"], false);
        assert!(x.hold.is_held("input-a"));
        assert_eq!(x.d.stops, [3]);
    }
    #[test]
    fn refused() {
        let mut x = Test::new();
        x.d.mode = "busy";
        x.fail(STOP, stop());
        assert_eq!(x.hold.stops(), 0);
    }
    #[test]
    fn managed() {
        let mut x = Test::new();
        x.d.mode = "managed";
        x.pass(STOP, stop());
        assert_eq!(x.d.stops, [3]);
        assert!(x.hold.is_held("input-a"));
    }
    #[test]
    fn pause() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert_eq!(x.d.pauses, [25.5]);
    }
    #[test]
    fn returned() {
        let mut x = Test::new();
        x.d.mode = "returned";
        x.pass(STOP, stop());
        assert_eq!(x.d.pauses, [25.5]);
    }
    #[test]
    fn old_idle() {
        let mut x = Test::new();
        x.d.mode = "gone_idle";
        x.pass(STOP, stop());
        assert!(x.d.pauses.is_empty());
        assert_eq!(x.hold.stops(), 0);
    }
    #[test]
    fn new_turn() {
        let mut x = Test::new();
        x.d.mode = "generation";
        assert_eq!(x.pass(STOP, stop())["execution_generation"], 4);
        assert!(x.d.pauses.is_empty());
    }
    #[test]
    fn unstopped() {
        let mut x = Test::new();
        x.d.mode = "unstopped";
        x.pass(STOP, stop());
        assert_eq!(x.hold.stops(), 0);
    }
    #[test]
    fn discard() {
        let mut x = Test::new();
        x.latched.latch(&turn(), "a").unwrap();
        x.pass(STOP, stop());
        assert_eq!(x.latched.discard(&turn()), 0);
    }
    #[test]
    fn failed_keep() {
        let mut x = Test::new();
        x.latched.latch(&turn(), "a").unwrap();
        x.d.mode = "busy";
        x.fail(STOP, stop());
        assert_eq!(x.latched.discard(&turn()), 1);
    }
    #[test]
    fn omitted() {
        let mut x = Test::new();
        let mut p = stop();
        p.as_object_mut().unwrap().remove("hold_queue");
        x.pass(STOP, p);
        assert!(x.d.pauses.is_empty());
        assert_eq!(x.hold.stops(), 0);
    }
    #[test]
    fn explicit() {
        let mut x = Test::new();
        let mut p = stop();
        p["hold_queue"] = json!(false);
        x.pass(STOP, p);
        assert_eq!(x.d.pauses, [25.5]);
        assert_eq!(x.hold.stops(), 0);
    }
    #[test]
    fn text() {
        let mut x = Test::new();
        let mut p = stop();
        p["hold_queue"] = json!("true");
        x.fail(STOP, p);
        assert!(x.d.stops.is_empty());
    }
    #[test]
    fn number() {
        let mut x = Test::new();
        let mut p = stop();
        p["hold_queue"] = json!(1);
        x.fail(STOP, p);
        assert!(x.d.stops.is_empty());
    }
    #[test]
    fn list() {
        let mut x = Test::new();
        let mut p = stop();
        p["hold_queue"] = json!([]);
        x.fail(STOP, p);
        assert!(x.d.stops.is_empty());
    }
    #[test]
    fn object() {
        let mut x = Test::new();
        let mut p = stop();
        p["hold_queue"] = json!({});
        x.fail(STOP, p);
        assert!(x.d.stops.is_empty());
    }
}

mod settings {
    use super::*;
    #[test]
    fn busy() {
        let mut x = Test::new();
        let r = x.pass(SET, set("busy", json!("steer")));
        assert_eq!(r["value"], "steer");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn interrupt() {
        let mut x = Test::new();
        let r = x.pass(SET, set("busy", json!("interrupt")));
        assert_eq!(r["value"], "interrupt");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn cycle() {
        let mut x = Test::new();
        let r = x.pass(SET, set("verbose", json!("cycle")));
        assert_eq!(r["value"], "verbose");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn reasoning() {
        let mut x = Test::new();
        let r = x.pass(SET, set("show_reasoning", json!(true)));
        assert_eq!(r["value"], "1");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn hide() {
        let mut x = Test::new();
        let r = x.pass(SET, set("show_reasoning", json!("off")));
        assert_eq!(r["value"], "0");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn flag() {
        let mut x = Test::new();
        let r = x.pass(SET, set("yolo", json!(true)));
        assert_eq!(r["value"], "1");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn disabled() {
        let mut x = Test::new();
        let r = x.pass(SET, set("yolo", json!("false")));
        assert_eq!(r["value"], "0");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn toggle() {
        let mut x = Test::new();
        let r = x.pass(SET, set("yolo", json!(null)));
        assert_eq!(r["value"], "1");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn priority() {
        let mut x = Test::new();
        let r = x.pass(SET, set("service_tier", json!("fast")));
        assert_eq!(r["value"], "priority");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn normal() {
        let mut x = Test::new();
        let r = x.pass(SET, set("service_tier", json!("normal")));
        assert_eq!(r["value"], "normal");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn cold() {
        let mut x = Test::new();
        let r = x.pass(SET, set("service_tier", json!("cold")));
        assert_eq!(r["value"], "cold");
        assert_eq!(x.d.events, [r]);
    }
    #[test]
    fn rollback() {
        let mut x = Test::new();
        x.d.mode = "readonly";
        x.fail(SET, set("yolo", json!(true)));
        assert!(!x.flags.enabled("route"));
    }
    #[test]
    fn profile_only() {
        let mut x = Test::new();
        assert!(x.call(GET, json!({"key":"busy"})).get("error").is_some());
        assert_eq!(x.d.snapshots.get(), 0);
    }
    #[test]
    fn model() {
        let mut x = Test::new();
        x.fail(SET, set("model", json!("unknown")));
    }
    #[test]
    fn roundtrip() {
        let mut x = Test::new();
        x.pass(SET, set("busy", json!("interrupt")));
        assert_eq!(x.pass(GET, get("busy"))["value"], "interrupt");
    }
    #[test]
    fn persistence() {
        let mut x = Test::new();
        x.pass(SET, set("yolo", json!(true)));
        assert_eq!(x.d.persisted, [true]);
    }
    #[test]
    fn read() {
        let mut x = Test::new();
        x.t.draining(true);
        assert_eq!(x.pass(GET, get("busy"))["value"], "queue");
    }
}

mod files {
    use super::*;
    #[test]
    fn stored() {
        let mut x = Test::new();
        let mut p = x.media();
        x.pass(STEER, p.take());
        assert_eq!(x.d.files[0]["media_types"], json!(["image/gif"]));
    }
    #[test]
    fn notes() {
        let mut x = Test::new();
        let mut p = x.media();
        x.pass(STEER, p.take());
        let text = x.d.messages[0]["text"].as_str().unwrap();
        assert!(text.contains("vision_analyze"));
        assert!(text.ends_with("続けて"));
    }
    #[test]
    fn immutable() {
        let mut x = Test::new();
        let mut p = x.media();
        let path = p["attachments"][0]["path"].as_str().unwrap().to_owned();
        x.pass(STEER, p.take());
        let stored = x.d.files[0]["media"][0]["path"].as_str().unwrap();
        assert_ne!(stored, path);
        std::fs::remove_file(path).unwrap();
        assert_eq!(std::fs::read(stored).unwrap(), b"GIF89a");
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = x.media();
        p["text"] = json!("");
        assert_eq!(x.pass(STEER, p)["text"], "");
        assert!(x.d.messages[0]["text"]
            .as_str()
            .unwrap()
            .contains("vision_analyze"));
    }
    #[test]
    fn raw() {
        let mut x = Test::new();
        let mut p = x.media();
        let r = x.pass(STEER, p.take());
        assert!(!r.to_string().contains("retained"));
        assert_eq!(r["text"], msg()["text"]);
    }
    #[test]
    fn redirect() {
        let mut x = Test::new();
        let mut p = x.media();
        x.fail(REDIRECT, p.take());
        assert!(x.d.files.is_empty());
    }
    #[test]
    fn small() {
        let mut x = Test::new();
        let mut p = x.media();
        x.limit = 5;
        x.fail(STEER, p.take());
    }
    #[test]
    fn zero() {
        let mut x = Test::new();
        let mut p = x.media();
        x.limit = 0;
        x.fail(STEER, p.take());
    }
    #[test]
    fn disabled() {
        let mut x = Test::new();
        let mut p = x.media();
        x.limit = 99;
        x.fail(STEER, p.take());
    }
    #[test]
    fn refused() {
        let mut x = Test::new();
        let mut p = x.media();
        x.d.mode = "unavailable";
        x.fail(STEER, p.take());
    }
    #[test]
    fn stale() {
        let mut x = Test::new();
        let mut p = x.media();
        x.d.mode = "generation";
        x.fail(STEER, p.take());
        assert_eq!(x.d.files.len(), 1);
    }
    #[test]
    fn implicit() {
        let mut x = Test::new();
        let mut p = x.media();
        p.as_object_mut().unwrap().remove("attachments");
        x.pass(STEER, p);
        assert!(x.d.files.is_empty());
    }
    #[test]
    fn composer() {
        let mut x = Test::new();
        let mut p = x.media();
        x.pass(STEER, p.take());
        x.pass(
            "prompt.submit",
            json!({"session_id":"s","submission_id":"next","text":"next"}),
        );
        assert_eq!(x.h.calls[0]["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn bad_mime() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["mime"] = json!("image/png");
        x.fail(STEER, p);
        assert!(x.d.files.is_empty());
    }
    #[test]
    fn bad_path() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["path"] = json!("other");
        x.fail(STEER, p);
        assert!(x.d.files.is_empty());
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["path"] = json!("");
        x.fail(STEER, p);
        assert!(x.d.files.is_empty());
    }
    #[test]
    fn nil() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["mime"] = json!(null);
        x.fail(STEER, p);
        assert!(x.d.files.is_empty());
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["name"] = json!("input");
        x.fail(STEER, p);
        assert!(x.d.files.is_empty());
    }
    #[test]
    fn pdf() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["mime"] = json!("application/pdf");
        x.fail(STEER, p);
        assert!(x.d.files.is_empty());
    }
}
use amateras_agent::tui_gateway::method_ctx::{QueueHost, WithQueue};
impl QueueHost for Owner {
    fn queue_snapshot(&self, sid: &str) -> ControlResult<QueueSnapshot> {
        Ok(Driver::default().view(sid)?.snapshot)
    }
    fn queue_changed(&mut self, _: &str, change: QueueChange) {
        assert!(matches!(change, QueueChange::Resumed { .. }));
        self.calls.push(json!("resumed"))
    }
    fn deliver_queued(&mut self, _: &str, _: i64, _: &str, _: &str) -> ControlResult<bool> {
        panic!()
    }
}
impl Test {
    fn resume(&mut self) -> Value {
        let repo = SQLiteAdmissionRepository::new(&self.db);
        let mut transfers = SteerTransfers::new();
        let mut inner = WithQueue {
            host: &mut self.h,
            queue: queue(&repo),
            profile: "work",
            session: "s",
            transfers: &mut transfers,
            capture: None,
        };
        let mut host = WithTurn {
            host: &mut inner,
            owner: &mut self.d,
            profile: self.profile,
            epoch: 4,
            config: &mut self.config,
            flags: &mut self.flags,
            repo: &repo,
            hold: &mut self.hold,
            latched: &mut self.latched,
            transfers: &self.transfers,
            now: self.now,
            capture: None,
        };
        self.t.receive(&mut host,&json!({"jsonrpc":"2.0","id":9,"method":"prompt.resume_queue","params":{"session_id":"s"}}).to_string(),0).unwrap()
    }
}

mod queue_release {
    use super::*;
    #[test]
    fn local() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        assert!(x.resume().get("result").is_some());
        assert!(!x.hold.is_held("input-a"));
    }
    #[test]
    fn stored() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.resume();
        assert!(SQLiteAdmissionRepository::new(&x.db)
            .queue_hold("s")
            .unwrap()
            .is_empty());
    }
    #[test]
    fn notified() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.resume();
        assert_eq!(x.h.calls, [json!("resumed")]);
    }
    #[test]
    fn newer() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.d.mode = "stop";
        x.resume();
        assert!(x.hold.is_held("input-a"));
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.d.mode = "offline";
        assert!(x.resume().get("error").is_some());
        assert!(x.hold.is_held("input-a"));
    }
    #[test]
    fn changed() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.d.mode = "instance";
        assert!(x.resume().get("error").is_some());
        assert!(x.hold.is_held("input-a"));
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.h.revoked = true;
        assert!(x.resume().get("error").is_some());
        assert!(x.hold.is_held("input-a"));
    }
    #[test]
    fn readonly() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert!(x.resume().get("error").is_some());
        assert!(x.hold.is_held("input-a"));
    }
    #[test]
    fn repeated() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.resume();
        assert!(x.resume().get("result").is_some());
        assert!(!x.hold.is_held("input-a"));
    }
    #[test]
    fn second_stop() {
        let mut x = Test::new();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        x.d.snapshots.set(0);
        x.resume();
        x.pass(STOP, stop());
        assert!(x.hold.is_held("input-a"));
        assert_eq!(x.hold.stops(), 2);
    }
}
