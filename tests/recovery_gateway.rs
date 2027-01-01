#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    gateway::session_contract::{ExecutionState, SessionHandle, SessionRef},
    tui_gateway::method_ctx::{QueueHost, WithQueue},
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
    changes: Vec<QueueChange>,
    messages: Vec<String>,
    snapshots: std::cell::Cell<usize>,
    mode: &'static str,
    stops: Vec<i64>,
    cancels: Vec<CancelTarget>,
    resolved: Vec<Value>,
    inspected: Vec<String>,
    pending: Option<Value>,
    shown: Option<Value>,
    holds: BTreeMap<String, Value>,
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

impl QueueHost for Owner {
    fn queue_snapshot(&self, sid: &str) -> ControlResult<QueueSnapshot> {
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
        Ok(r)
    }
    fn queue_changed(&mut self, sid: &str, c: QueueChange) {
        assert_eq!(sid, "s");
        self.changes.push(c)
    }
    fn deliver_queued(
        &mut self,
        sid: &str,
        g: i64,
        id: &str,
        message: &str,
    ) -> ControlResult<bool> {
        assert_eq!((sid, g, id), ("s", 3, "a"));
        self.messages.push(message.into());
        match self.mode {
            "lost" => Err(AuthorityRefusal::new("lost")),
            "refused" => Ok(false),
            _ => Ok(true),
        }
    }
}

use amateras_agent::{
    gateway::session_input_cancel::{CancelTarget, CancelledInputs},
    persistence::workers::executions::DetachedStatus,
    tui_gateway::method_ctx::{RecoveryHost, WithRecovery},
};
use std::collections::BTreeMap;
impl RecoveryHost for Owner {
    fn stop_claim(&mut self, s: &str, e: u64, g: i64) -> ControlResult<()> {
        assert_eq!((s, e), ("s", 4));
        self.stops.push(g);
        match self.mode {
            "stale" => Err(AuthorityRefusal::new("stale_generation")),
            "busy" => Err(AuthorityRefusal::new("busy")),
            _ => Ok(()),
        }
    }
    fn cancelled(&mut self, s: &str, t: &CancelTarget, _: &Value) {
        assert_eq!(s, "s");
        self.cancels.push(t.clone())
    }
    fn pending_capture(&self, s: &str, id: &str) -> ControlResult<Option<Value>> {
        assert_eq!(s, "s");
        assert_eq!(id, if self.mode == "second" { "b" } else { "a" });
        if self.mode == "unreadable" {
            return Err(AuthorityRefusal::new("storage_unavailable"));
        }
        Ok(self.pending.clone())
    }
    fn filter_result(&self, s: &str) -> String {
        s.replace("private", "filtered")
    }
    fn resolved(&mut self, s: &str, leader: &AdmissionRecord, members: &[AdmissionRecord]) {
        assert_eq!(s, "s");
        assert_eq!(leader.status, AdmissionStatus::Terminal);
        self.pending = None;
        self.resolved.push(json!({"leader":leader.admission_id,"outcome":leader.outcome,"members":members.iter().map(|m|m.admission_id.as_str()).collect::<Vec<_>>() }))
    }
    fn publication(
        &self,
        _sid: &str,
        _id: &str,
    ) -> ControlResult<Option<amateras_agent::gateway::session_results::ReceiptPublication>> {
        if self.shown.is_none() && self.mode != "publishing" {
            return Ok(None);
        }
        Ok(Some(
            amateras_agent::gateway::session_results::ReceiptPublication {
                epoch: if self.mode == "previous" { 2 } else { 4 },
                generation: if self.mode == "new_turn" { 4 } else { 3 },
                shown: match self.mode {
                    "publishing" => None,
                    "failed" => Some(Settlement::Failed),
                    "interrupted" => Some(Settlement::Interrupted),
                    "rejected" => Some(Settlement::Rejected),
                    _ => Some(Settlement::Completed),
                },
            },
        ))
    }
    fn shown_result(&self, s: &str, id: &str) -> ControlResult<Option<Value>> {
        assert_eq!(s, "s");
        assert!(!id.is_empty());
        if self.mode == "no_shown" {
            panic!("unnecessary read")
        }
        Ok(self.shown.clone())
    }
    fn detached_holds(&self, s: &str, e: u64) -> ControlResult<BTreeMap<String, Value>> {
        assert_eq!((s, e), ("s", 4));
        Ok(self.holds.clone())
    }
    fn inspect_hold(&mut self, s: &str, e: u64, h: &Value) -> ControlResult<DetachedStatus> {
        assert_eq!((s, e), ("s", 4));
        self.inspected
            .push(h["execution_id"].as_str().unwrap().into());
        match self.mode {
            "missing_hold" => Ok(DetachedStatus::Missing),
            "alive" => Ok(DetachedStatus::Alive),
            "dead" => Ok(DetachedStatus::Dead),
            "failed" => Err(AuthorityRefusal::new("storage_unavailable")),
            _ => Ok(DetachedStatus::Unverified),
        }
    }
}
struct Test {
    db: rusqlite::Connection,
    t: Transport,
    h: Owner,
    _temp: Temp,
    transfers: SteerTransfers,
    table: CancelledInputs,
    now: f64,
    transport: &'static str,
}
const CANCEL: &str = "prompt.cancel";
const READ: &str = "prompt.receipt";
const CHECK: &str = "prompt.recheck_detached_hold";
const RESOLVE: &str = "prompt.resolve_unknown";
const SUBMIT: &str = "prompt.submit";
fn request() -> Value {
    json!({"session_id":"s","admission_id":"a","execution_generation":3})
}
fn full() -> Value {
    json!({"session_id":"s","admission_id":"a","include_result":true})
}
fn submit() -> Value {
    json!({"session_id":"s","submission_id":"late","text":"next"})
}
fn late() -> Value {
    json!({"session_id":"s","input_id":"late"})
}
fn example() -> Value {
    json!({"result":{"final_response":"private","messages":[]},"usage":{"tokens":12},"internal":"not on wire"})
}
fn table(s: &str, p: &str, e: u64) -> CancelledInputs {
    CancelledInputs::new(
        SessionRef {
            session_id: s.into(),
            profile_id: p.into(),
        },
        e,
    )
}
impl Test {
    fn new() -> Self {
        let db = database();
        original(&db);
        db.execute_batch(
            "ALTER TABLE sessions ADD COLUMN runtime_revision INTEGER DEFAULT 0;
ALTER TABLE sessions ADD COLUMN revision INTEGER DEFAULT 0;
ALTER TABLE sessions ADD COLUMN row_count INTEGER DEFAULT 0;
ALTER TABLE sessions ADD COLUMN turn_started_at REAL;
ALTER TABLE sessions ADD COLUMN ended_at REAL;
CREATE TABLE messages(session_id TEXT,seq INTEGER,body TEXT);",
        )
        .unwrap();
        let temp = Temp::new();
        let (t, h) = setup(&temp);
        Self {
            db,
            t,
            h,
            _temp: temp,
            transfers: SteerTransfers::new(),
            table: table("s", "work", 4),
            now: 11.0,
            transport: "conn",
        }
    }
    fn unknown() -> Self {
        let x = Self::new();
        x.mark("a", "unknown", None);
        x
    }
    fn mark(&self, id: &str, status: &str, outcome: Option<&str>) {
        self.db.execute("UPDATE session_admissions SET status=?,outcome=?,generation=3 WHERE admission_id=?",rusqlite::params![status,outcome,id]).unwrap();
    }
    fn follower(&self) -> Value {
        add(&self.db, "b", json!({"text":"second"}));
        self.mark("b", "unknown", None);
        let mut p = request();
        p["admission_id"] = json!("b");
        p
    }
    fn reserve(&mut self) {
        self.h.holds.insert("job".into(),json!({"execution_id":"job","target_session_id":"s","generation":3,"admission_id":"a","check_deadline_at":10.0}));
    }
    fn save(&self, v: Value) {
        self.db
            .execute(
                "INSERT INTO state_meta(key,value) VALUES('gateway.admission.result.v1.a',?)",
                [v.to_string()],
            )
            .unwrap();
    }
    fn call(&mut self, m: &str, p: Value) -> Value {
        let repo = SQLiteAdmissionRepository::new(&self.db);
        let mut q = queue(&repo);
        let stop = stopped();
        if self.h.mode == "gate" {
            q.gate = AdmissionGate::Refuse(&stop)
        }
        let inner = WithQueue {
            host: &mut self.h,
            profile: "work",
            session: "s",
            queue: q,
            transfers: &mut self.transfers,
            capture: None,
        };
        let mut host = WithRecovery {
            inner,
            cancelled: &mut self.table,
            transport: self.transport,
            now: self.now,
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
        assert!(self.h.resolved.is_empty());
        assert!(self.h.cancels.is_empty());
    }
}

mod cancel_guard {
    use super::*;
    #[test]
    fn wrong_profile() {
        let mut x = Test::new();
        x.h.mode = "wrong_profile";
        x.fail(CANCEL, target());
    }
    #[test]
    fn wrong_session() {
        let mut x = Test::new();
        x.h.mode = "wrong_session";
        x.fail(CANCEL, target());
    }
    #[test]
    fn epoch() {
        let mut x = Test::new();
        x.h.mode = "epoch";
        x.fail(CANCEL, target());
    }
    #[test]
    fn invalid() {
        let mut x = Test::new();
        x.h.mode = "invalid";
        x.fail(CANCEL, target());
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.mode = "missing";
        x.fail(CANCEL, target());
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.h.mode = "offline";
        x.fail(CANCEL, target());
    }
    #[test]
    fn gate() {
        let mut x = Test::new();
        x.h.mode = "gate";
        x.fail(CANCEL, target());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(CANCEL, target());
    }
    #[test]
    fn foreign() {
        let mut x = Test::new();
        x.db.execute("UPDATE session_admissions SET principal_id='stranger'", [])
            .unwrap();
        x.fail(CANCEL, target());
    }
    #[test]
    fn other_chat() {
        let mut x = Test::new();
        x.db.execute(
            "UPDATE session_admissions SET target_session_id='other'",
            [],
        )
        .unwrap();
        x.fail(CANCEL, target());
    }
    #[test]
    fn unbound() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!("other");
        x.fail(CANCEL, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = target();
        p["user_id"] = json!("owner");
        x.fail(CANCEL, p);
    }
    #[test]
    fn capabilities() {
        let mut x = Test::new();
        let mut p = target();
        p["capabilities"] = json!(["session:control"]);
        x.fail(CANCEL, p);
    }
    #[test]
    fn unknown_id() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("missing");
        x.fail(CANCEL, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!(" ");
        x.fail(CANCEL, p);
    }
    #[test]
    fn bad_type() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!(false);
        x.fail(CANCEL, p);
    }
    #[test]
    fn null_id() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!(null);
        x.fail(CANCEL, p);
    }
    #[test]
    fn unexpected() {
        let mut x = Test::new();
        let mut p = target();
        p["execution_generation"] = json!(3);
        x.fail(CANCEL, p);
    }
    #[test]
    fn transport() {
        let mut x = Test::new();
        x.transport = "";
        x.fail(CANCEL, target());
    }
    #[test]
    fn wrong_table() {
        let mut x = Test::new();
        x.table = table("other", "work", 4);
        x.fail(CANCEL, target());
    }
    #[test]
    fn wrong_owner() {
        let mut x = Test::new();
        x.table = table("s", "wrong", 4);
        x.fail(CANCEL, target());
    }
    #[test]
    fn old_table() {
        let mut x = Test::new();
        x.table = table("s", "work", 3);
        x.fail(CANCEL, target());
    }
}

mod read_guard {
    use super::*;
    #[test]
    fn wrong_profile() {
        let mut x = Test::new();
        x.h.mode = "wrong_profile";
        x.fail(READ, full());
    }
    #[test]
    fn wrong_session() {
        let mut x = Test::new();
        x.h.mode = "wrong_session";
        x.fail(READ, full());
    }
    #[test]
    fn epoch() {
        let mut x = Test::new();
        x.h.mode = "epoch";
        x.fail(READ, full());
    }
    #[test]
    fn invalid() {
        let mut x = Test::new();
        x.h.mode = "invalid";
        x.fail(READ, full());
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.mode = "missing";
        x.fail(READ, full());
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.h.mode = "offline";
        x.fail(READ, full());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(READ, full());
    }
    #[test]
    fn foreign() {
        let mut x = Test::new();
        x.db.execute("UPDATE session_admissions SET principal_id='stranger'", [])
            .unwrap();
        x.fail(READ, full());
    }
    #[test]
    fn other_chat() {
        let mut x = Test::new();
        x.db.execute(
            "UPDATE session_admissions SET target_session_id='other'",
            [],
        )
        .unwrap();
        x.fail(READ, full());
    }
    #[test]
    fn unbound() {
        let mut x = Test::new();
        let mut p = full();
        p["session_id"] = json!("other");
        x.fail(READ, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = full();
        p["user_id"] = json!("owner");
        x.fail(READ, p);
    }
    #[test]
    fn capabilities() {
        let mut x = Test::new();
        let mut p = full();
        p["capabilities"] = json!(["session:control"]);
        x.fail(READ, p);
    }
    #[test]
    fn unknown_id() {
        let mut x = Test::new();
        let mut p = full();
        p["admission_id"] = json!("missing");
        x.fail(READ, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = full();
        p["admission_id"] = json!(" ");
        x.fail(READ, p);
    }
    #[test]
    fn bad_type() {
        let mut x = Test::new();
        let mut p = full();
        p["admission_id"] = json!(false);
        x.fail(READ, p);
    }
    #[test]
    fn null_id() {
        let mut x = Test::new();
        let mut p = full();
        p["admission_id"] = json!(null);
        x.fail(READ, p);
    }
    #[test]
    fn unexpected() {
        let mut x = Test::new();
        let mut p = full();
        p["execution_generation"] = json!(3);
        x.fail(READ, p);
    }
}

mod resolve_guard {
    use super::*;
    #[test]
    fn wrong_profile() {
        let mut x = Test::unknown();
        x.h.mode = "wrong_profile";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn wrong_session() {
        let mut x = Test::unknown();
        x.h.mode = "wrong_session";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn epoch() {
        let mut x = Test::unknown();
        x.h.mode = "epoch";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn invalid() {
        let mut x = Test::unknown();
        x.h.mode = "invalid";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn missing() {
        let mut x = Test::unknown();
        x.h.mode = "missing";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn offline() {
        let mut x = Test::unknown();
        x.h.mode = "offline";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn gate() {
        let mut x = Test::unknown();
        x.h.mode = "gate";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn revoked() {
        let mut x = Test::unknown();
        x.h.revoked = true;
        x.fail(RESOLVE, request());
    }
    #[test]
    fn foreign() {
        let mut x = Test::unknown();
        x.db.execute("UPDATE session_admissions SET principal_id='stranger'", [])
            .unwrap();
        x.fail(RESOLVE, request());
    }
    #[test]
    fn other_chat() {
        let mut x = Test::unknown();
        x.db.execute(
            "UPDATE session_admissions SET target_session_id='other'",
            [],
        )
        .unwrap();
        x.fail(RESOLVE, request());
    }
    #[test]
    fn unbound() {
        let mut x = Test::unknown();
        let mut p = request();
        p["session_id"] = json!("other");
        x.fail(RESOLVE, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::unknown();
        let mut p = request();
        p["user_id"] = json!("owner");
        x.fail(RESOLVE, p);
    }
    #[test]
    fn capabilities() {
        let mut x = Test::unknown();
        let mut p = request();
        p["capabilities"] = json!(["session:control"]);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn unknown_id() {
        let mut x = Test::unknown();
        let mut p = request();
        p["admission_id"] = json!("missing");
        x.fail(RESOLVE, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::unknown();
        let mut p = request();
        p["admission_id"] = json!(" ");
        x.fail(RESOLVE, p);
    }
    #[test]
    fn bad_type() {
        let mut x = Test::unknown();
        let mut p = request();
        p["admission_id"] = json!(false);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn null_id() {
        let mut x = Test::unknown();
        let mut p = request();
        p["admission_id"] = json!(null);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::unknown();
        let mut p = request();
        p["execution_generation"] = json!(0);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn older() {
        let mut x = Test::unknown();
        let mut p = request();
        p["execution_generation"] = json!(2);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn newer() {
        let mut x = Test::unknown();
        let mut p = request();
        p["execution_generation"] = json!(4);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn text() {
        let mut x = Test::unknown();
        let mut p = request();
        p["execution_generation"] = json!("3");
        x.fail(RESOLVE, p);
    }
    #[test]
    fn null_generation() {
        let mut x = Test::unknown();
        let mut p = request();
        p["execution_generation"] = json!(null);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn fraction() {
        let mut x = Test::unknown();
        let mut p = request();
        p["execution_generation"] = json!(3.4);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn negative() {
        let mut x = Test::unknown();
        let mut p = request();
        p["execution_generation"] = json!(-1);
        x.fail(RESOLVE, p);
    }
    #[test]
    fn transport() {
        let mut x = Test::unknown();
        x.transport = "";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn wrong_table() {
        let mut x = Test::unknown();
        x.table = table("other", "work", 4);
        x.fail(RESOLVE, request());
    }
    #[test]
    fn wrong_owner() {
        let mut x = Test::unknown();
        x.table = table("s", "wrong", 4);
        x.fail(RESOLVE, request());
    }
    #[test]
    fn old_table() {
        let mut x = Test::unknown();
        x.table = table("s", "work", 3);
        x.fail(RESOLVE, request());
    }
}

mod inspect_guard {
    use super::*;
    #[test]
    fn wrong_profile() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "wrong_profile";
        x.fail(CHECK, request());
    }
    #[test]
    fn wrong_session() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "wrong_session";
        x.fail(CHECK, request());
    }
    #[test]
    fn epoch() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "epoch";
        x.fail(CHECK, request());
    }
    #[test]
    fn invalid() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "invalid";
        x.fail(CHECK, request());
    }
    #[test]
    fn missing() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "missing";
        x.fail(CHECK, request());
    }
    #[test]
    fn offline() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "offline";
        x.fail(CHECK, request());
    }
    #[test]
    fn gate() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "gate";
        x.fail(CHECK, request());
    }
    #[test]
    fn revoked() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.revoked = true;
        x.fail(CHECK, request());
    }
    #[test]
    fn foreign() {
        let mut x = Test::unknown();
        x.reserve();
        x.db.execute("UPDATE session_admissions SET principal_id='stranger'", [])
            .unwrap();
        x.fail(CHECK, request());
    }
    #[test]
    fn other_chat() {
        let mut x = Test::unknown();
        x.reserve();
        x.db.execute(
            "UPDATE session_admissions SET target_session_id='other'",
            [],
        )
        .unwrap();
        x.fail(CHECK, request());
    }
    #[test]
    fn unbound() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["session_id"] = json!("other");
        x.fail(CHECK, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["user_id"] = json!("owner");
        x.fail(CHECK, p);
    }
    #[test]
    fn capabilities() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["capabilities"] = json!(["session:control"]);
        x.fail(CHECK, p);
    }
    #[test]
    fn unknown_id() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["admission_id"] = json!("missing");
        x.fail(CHECK, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["admission_id"] = json!(" ");
        x.fail(CHECK, p);
    }
    #[test]
    fn bad_type() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["admission_id"] = json!(false);
        x.fail(CHECK, p);
    }
    #[test]
    fn null_id() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["admission_id"] = json!(null);
        x.fail(CHECK, p);
    }
    #[test]
    fn zero() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["execution_generation"] = json!(0);
        x.fail(CHECK, p);
    }
    #[test]
    fn older() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["execution_generation"] = json!(2);
        x.fail(CHECK, p);
    }
    #[test]
    fn newer() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["execution_generation"] = json!(4);
        x.fail(CHECK, p);
    }
    #[test]
    fn text() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["execution_generation"] = json!("3");
        x.fail(CHECK, p);
    }
    #[test]
    fn null_generation() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["execution_generation"] = json!(null);
        x.fail(CHECK, p);
    }
    #[test]
    fn fraction() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["execution_generation"] = json!(3.4);
        x.fail(CHECK, p);
    }
    #[test]
    fn negative() {
        let mut x = Test::unknown();
        x.reserve();
        let mut p = request();
        p["execution_generation"] = json!(-1);
        x.fail(CHECK, p);
    }
    #[test]
    fn transport() {
        let mut x = Test::unknown();
        x.reserve();
        x.transport = "";
        x.fail(CHECK, request());
    }
    #[test]
    fn wrong_table() {
        let mut x = Test::unknown();
        x.reserve();
        x.table = table("other", "work", 4);
        x.fail(CHECK, request());
    }
    #[test]
    fn wrong_owner() {
        let mut x = Test::unknown();
        x.reserve();
        x.table = table("s", "wrong", 4);
        x.fail(CHECK, request());
    }
    #[test]
    fn old_table() {
        let mut x = Test::unknown();
        x.reserve();
        x.table = table("s", "work", 3);
        x.fail(CHECK, request());
    }
}

mod cancel_rpc {
    use super::*;
    #[test]
    fn receipt() {
        let mut x = Test::new();
        assert_eq!(x.pass(CANCEL, target()), x.pass(READ, target()));
    }
    #[test]
    fn queued() {
        let mut x = Test::new();
        assert_eq!(x.pass(CANCEL, target())["outcome"], "cancelled");
        assert_eq!(x.h.cancels, [CancelTarget::Admission("a".into())]);
    }
    #[test]
    fn input_id() {
        let mut x = Test::new();
        assert_eq!(
            x.pass(CANCEL, json!({"session_id":"s","input_id":"input-a"}))["admission_id"],
            "a"
        );
    }
    #[test]
    fn replay() {
        let mut x = Test::new();
        assert_eq!(x.pass(CANCEL, target()), x.pass(CANCEL, target()));
        assert!(x.h.stops.is_empty());
    }
    #[test]
    fn started() {
        let mut x = Test::new();
        x.mark("a", "started", None);
        assert_eq!(x.pass(CANCEL, target())["status"], "started");
        assert_eq!(x.h.stops, [3]);
    }
    #[test]
    fn stale() {
        let mut x = Test::new();
        x.mark("a", "started", None);
        x.h.mode = "stale";
        x.pass(CANCEL, target());
        assert_eq!(x.h.stops, [3]);
    }
    #[test]
    fn busy() {
        let mut x = Test::new();
        x.mark("a", "started", None);
        x.h.mode = "busy";
        x.fail(CANCEL, target());
        assert_eq!(x.h.stops, [3]);
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        x.mark("a", "unknown", None);
        x.fail(CANCEL, target());
        assert!(x.h.stops.is_empty());
    }
    #[test]
    fn steering() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("steering"));
        x.fail(CANCEL, target());
        assert!(x.h.stops.is_empty());
    }
    #[test]
    fn batch() {
        let mut x = Test::new();
        running(&x.db);
        let v=x.pass(CANCEL,json!({"session_id":"s","input_ids":["input-a","late","input-a"],"admission_ids":["live","a"]}));
        assert_eq!(x.h.stops, [3]);
        assert_eq!(v["terminal_input_ids"], json!(["late", "input-a"]));
        assert_eq!(v["cancelled_input_ids"], v["terminal_input_ids"]);
    }
    #[test]
    fn mixed() {
        let mut x = Test::new();
        x.fail(
            CANCEL,
            json!({"session_id":"s","input_id":"i","admission_id":"a"}),
        );
        assert_queued(&x.db);
    }
    #[test]
    fn empty_batch() {
        let mut x = Test::new();
        x.fail(CANCEL, json!({"session_id":"s","input_ids":[]}));
        assert_queued(&x.db);
    }
    #[test]
    fn none() {
        let mut x = Test::new();
        x.fail(CANCEL, json!({"session_id":"s"}));
        assert_queued(&x.db);
    }
    #[test]
    fn singular_list() {
        let mut x = Test::new();
        x.fail(
            CANCEL,
            json!({"session_id":"s","input_id":"i","admission_ids":["a"]}),
        );
        assert_queued(&x.db);
    }
    #[test]
    fn malformed() {
        let mut x = Test::new();
        x.fail(CANCEL, json!({"session_id":"s","input_ids":[1]}));
        assert_queued(&x.db);
    }
    #[test]
    fn bad_id() {
        let mut x = Test::new();
        x.fail(CANCEL, json!({"session_id":"s","admission_ids":[""]}));
        assert_queued(&x.db);
    }
}

mod withdrawn {
    use super::*;
    #[test]
    fn late_submit() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        assert_eq!(x.pass(SUBMIT, submit()), marker);
        assert!(x.h.calls.is_empty());
    }
    #[test]
    fn repeat() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        assert_eq!(x.pass(CANCEL, late()), marker);
    }
    #[test]
    fn again() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        x.pass(SUBMIT, submit());
        assert_eq!(x.pass(SUBMIT, submit()), marker);
        assert!(x.h.calls.is_empty());
    }
    #[test]
    fn other_id() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        let mut p = submit();
        p["submission_id"] = json!("new");
        assert_ne!(x.pass(SUBMIT, p), marker);
        assert_eq!(x.h.calls.len(), 1);
    }
    #[test]
    fn alias() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        assert_eq!(
            x.pass(
                SUBMIT,
                json!({"session_id":"s","text":"test","input_id":"late"})
            ),
            marker
        );
    }
    #[test]
    fn queued() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        let mut p = submit();
        p["queued"] = json!(true);
        assert_eq!(x.pass(SUBMIT, p), marker);
    }
    #[test]
    fn sequence() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        assert_eq!(marker["sequence"], 0);
    }
    #[test]
    fn status() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        assert_eq!(marker["status"], "terminal");
    }
    #[test]
    fn outcome() {
        let mut x = Test::new();
        let marker = x.pass(CANCEL, late());
        assert_eq!(marker["outcome"], "cancelled");
    }
}

mod resolution {
    use super::*;
    #[test]
    fn outcome() {
        let mut x = Test::unknown();
        assert_eq!(x.pass(RESOLVE, request())["outcome"], "interrupted");
    }
    #[test]
    fn published() {
        let mut x = Test::unknown();
        x.pass(RESOLVE, request());
        assert_eq!(
            x.h.resolved,
            [json!({"leader":"a","outcome":"interrupted","members":["a"]})]
        );
    }
    #[test]
    fn durable() {
        let mut x = Test::unknown();
        assert_eq!(x.pass(RESOLVE, request()), x.pass(READ, target()));
    }
    #[test]
    fn retry() {
        let mut x = Test::unknown();
        assert_eq!(x.pass(RESOLVE, request()), x.pass(RESOLVE, request()));
        assert_eq!(x.h.resolved.len(), 1);
    }
    #[test]
    fn previous() {
        let mut x = Test::unknown();
        x.db.execute("UPDATE session_admissions SET owner_epoch=2", [])
            .unwrap();
        x.h.mode = "unreadable";
        assert_eq!(x.pass(RESOLVE, request())["outcome"], "interrupted");
    }
    #[test]
    fn queued() {
        let mut x = Test::unknown();
        x.mark("a", "queued", None);
        x.fail(RESOLVE, request());
    }
    #[test]
    fn active() {
        let mut x = Test::unknown();
        x.mark("a", "started", None);
        x.fail(RESOLVE, request());
    }
    #[test]
    fn completed() {
        let mut x = Test::unknown();
        x.mark("a", "terminal", Some("completed"));
        x.fail(RESOLVE, request());
    }
    #[test]
    fn cancelled() {
        let mut x = Test::unknown();
        x.mark("a", "terminal", Some("cancelled"));
        x.fail(RESOLVE, request());
    }
    #[test]
    fn readonly() {
        let mut x = Test::unknown();
        x.db.execute_batch("PRAGMA query_only=ON").unwrap();
        x.fail(RESOLVE, request());
        assert_eq!(row(&x.db, "a").status, AdmissionStatus::Unknown);
    }
    #[test]
    fn expired() {
        let mut x = Test::unknown();
        x.db.execute("UPDATE runtime_epoch SET epoch=7", [])
            .unwrap();
        x.fail(RESOLVE, request());
    }
    #[test]
    fn pending_read() {
        let mut x = Test::unknown();
        x.h.mode = "unreadable";
        x.fail(RESOLVE, request());
    }
    #[test]
    fn boundary() {
        let mut x = Test::unknown();
        x.db.execute(
            "INSERT INTO messages VALUES('s',0,?)",
            [json!({"role":"user","content":"open"}).to_string()],
        )
        .unwrap();
        x.pass(RESOLVE, request());
        let body: String =
            x.db.query_row(
                "SELECT body FROM messages ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["display_kind"],
            "failed_turn"
        );
    }
    #[test]
    fn later() {
        let mut x = Test::unknown();
        add(&x.db, "b", json!({"text":"another"}));
        x.pass(RESOLVE, request());
        assert_eq!(row(&x.db, "b").status, AdmissionStatus::Queued);
    }
}

mod group {
    use super::*;
    #[test]
    fn requested() {
        let mut x = Test::unknown();
        let p = x.follower();
        assert_eq!(x.pass(RESOLVE, p)["admission_id"], "b");
    }
    #[test]
    fn both() {
        let mut x = Test::unknown();
        let p = x.follower();
        x.pass(RESOLVE, p);
        assert_eq!(row(&x.db, "a").status, AdmissionStatus::Terminal);
        assert_eq!(row(&x.db, "b").status, AdmissionStatus::Terminal);
    }
    #[test]
    fn leader() {
        let mut x = Test::unknown();
        let p = x.follower();
        x.pass(RESOLVE, p);
        assert_eq!(x.h.resolved[0]["leader"], "a");
    }
    #[test]
    fn members() {
        let mut x = Test::unknown();
        let p = x.follower();
        x.pass(RESOLVE, p);
        assert_eq!(x.h.resolved[0]["members"], json!(["a", "b"]));
    }
    #[test]
    fn shared() {
        let mut x = Test::unknown();
        let p = x.follower();
        x.h.pending = Some(example());
        x.pass(RESOLVE, p);
        let mut v = full();
        v["admission_id"] = json!("b");
        assert_eq!(x.pass(READ, v)["result"], x.pass(READ, full())["result"]);
    }
    #[test]
    fn retry() {
        let mut x = Test::unknown();
        let p = x.follower();
        let v = x.pass(RESOLVE, p.clone());
        assert_eq!(x.pass(RESOLVE, p), v);
        assert_eq!(x.h.resolved.len(), 1);
    }
    #[test]
    fn held() {
        let mut x = Test::unknown();
        let p = x.follower();
        x.reserve();
        assert_eq!(x.pass(CHECK, p)["status"], "unverified");
    }
    #[test]
    fn wrong_hold() {
        let mut x = Test::unknown();
        let p = x.follower();
        x.reserve();
        x.h.holds.get_mut("job").unwrap()["admission_id"] = json!("b");
        x.fail(CHECK, p);
    }
    #[test]
    fn other_generation() {
        let mut x = Test::unknown();
        let p = x.follower();
        x.db.execute(
            "UPDATE session_admissions SET generation=2 WHERE admission_id='a'",
            [],
        )
        .unwrap();
        x.h.mode = "second";
        x.pass(RESOLVE, p);
        assert_eq!(row(&x.db, "a").status, AdmissionStatus::Unknown);
        assert_eq!(x.h.resolved[0]["members"], json!(["b"]));
    }
}

mod captured {
    use super::*;
    #[test]
    fn completed() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        assert_eq!(x.pass(RESOLVE, request())["outcome"], "completed");
    }
    #[test]
    fn retry() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        assert_eq!(x.pass(RESOLVE, request()), x.pass(RESOLVE, request()));
        assert_eq!(x.h.resolved.len(), 1);
    }
    #[test]
    fn cleared() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.pass(RESOLVE, request());
        assert!(x.h.pending.is_none());
    }
    #[test]
    fn filtered() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.pass(RESOLVE, request());
        assert_eq!(x.pass(READ, full())["result"]["final_response"], "filtered");
    }
    #[test]
    fn usage() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.pass(RESOLVE, request());
        assert_eq!(x.pass(READ, full())["usage"]["tokens"], 12);
    }
    #[test]
    fn private() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.pass(RESOLVE, request());
        assert!(!x.pass(READ, full()).to_string().contains("not on wire"));
    }
    #[test]
    fn rollback() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON sessions BEGIN SELECT RAISE(ABORT,'write');END;",
        )
        .unwrap();
        x.fail(RESOLVE, request());
        assert!(x.h.pending.is_some());
        assert_eq!(row(&x.db, "a").status, AdmissionStatus::Unknown);
        assert!(x.h.resolved.is_empty());
    }
    #[test]
    fn malformed() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.h.pending = Some(json!({"result":123}));
        x.fail(RESOLVE, request());
        assert!(x.h.pending.is_some());
    }
    #[test]
    fn failed() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.h.pending.as_mut().unwrap()["result"]["failed"] = json!(true);
        assert_eq!(x.pass(RESOLVE, request())["outcome"], "failed");
    }
    #[test]
    fn error() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.h.pending.as_mut().unwrap()["result"]["error"] = json!("failure");
        assert_eq!(x.pass(RESOLVE, request())["outcome"], "failed");
    }
    #[test]
    fn interrupted() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.h.pending.as_mut().unwrap()["result"]["interrupted"] = json!(true);
        assert_eq!(x.pass(RESOLVE, request())["outcome"], "interrupted");
    }
    #[test]
    fn silenced() {
        let mut x = Test::unknown();
        x.h.pending = Some(example());
        x.h.pending.as_mut().unwrap()["result"]["silenced"] = json!(true);
        assert_eq!(x.pass(RESOLVE, request())["outcome"], "completed");
    }
}

mod inspection {
    use super::*;
    #[test]
    fn alive() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "alive";
        assert_eq!(x.pass(CHECK, request()), json!({"status":"alive"}));
        assert_eq!(x.h.inspected, ["job"]);
        assert_eq!(row(&x.db, "a").status, AdmissionStatus::Unknown);
    }
    #[test]
    fn dead() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "dead";
        assert_eq!(x.pass(CHECK, request()), json!({"status":"dead"}));
        assert_eq!(x.h.inspected, ["job"]);
        assert_eq!(row(&x.db, "a").status, AdmissionStatus::Unknown);
    }
    #[test]
    fn unverified() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "unverified";
        assert_eq!(x.pass(CHECK, request()), json!({"status":"unverified"}));
        assert_eq!(x.h.inspected, ["job"]);
        assert_eq!(row(&x.db, "a").status, AdmissionStatus::Unknown);
    }
    #[test]
    fn missing() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "missing_hold";
        x.fail(CHECK, request());
    }
    #[test]
    fn failure() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.mode = "failed";
        x.fail(CHECK, request());
    }
    #[test]
    fn early() {
        let mut x = Test::unknown();
        x.reserve();
        x.now = 9.0;
        x.fail(CHECK, request());
        assert!(x.h.inspected.is_empty());
    }
    #[test]
    fn edge() {
        let mut x = Test::unknown();
        x.reserve();
        x.now = 10.0;
        x.pass(CHECK, request());
        assert_eq!(x.h.inspected, ["job"]);
    }
    #[test]
    fn active() {
        let mut x = Test::unknown();
        x.reserve();
        x.mark("a", "started", None);
        x.fail(CHECK, request());
        assert!(x.h.inspected.is_empty());
    }
    #[test]
    fn removed() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.holds.clear();
        x.fail(CHECK, request());
    }
    #[test]
    fn wrong_ticket() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.holds.get_mut("job").unwrap()["admission_id"] = json!("b");
        x.fail(CHECK, request());
        assert!(x.h.inspected.is_empty());
    }
    #[test]
    fn wrong_generation() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.holds.get_mut("job").unwrap()["generation"] = json!(4);
        x.fail(CHECK, request());
        assert!(x.h.inspected.is_empty());
    }
    #[test]
    fn wrong_session() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.holds.get_mut("job").unwrap()["target_session_id"] = json!("other");
        x.fail(CHECK, request());
        assert!(x.h.inspected.is_empty());
    }
    #[test]
    fn wrong_deadline() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.holds.get_mut("job").unwrap()["check_deadline_at"] = json!(null);
        x.fail(CHECK, request());
        assert!(x.h.inspected.is_empty());
    }
    #[test]
    fn wrong_key() {
        let mut x = Test::unknown();
        x.reserve();
        x.h.holds.get_mut("job").unwrap()["execution_id"] = json!("job2");
        x.fail(CHECK, request());
        assert!(x.h.inspected.is_empty());
    }
}

mod receipts {
    use super::*;
    #[test]
    fn absent() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        assert!(x.pass(READ, full()).get("result").is_none());
    }
    #[test]
    fn saved() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.save(example());
        assert_eq!(x.pass(READ, full())["usage"]["tokens"], 12);
    }
    #[test]
    fn shown() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.h.shown = Some(example());
        assert_eq!(x.pass(READ, full())["usage"]["tokens"], 12);
    }
    #[test]
    fn priority() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.save(json!({"result":"durable"}));
        x.h.shown = Some(example());
        assert_eq!(x.pass(READ, full())["result"], "durable");
    }
    #[test]
    fn compact() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.save(example());
        x.h.mode = "no_shown";
        assert!(x.pass(READ, target()).get("result").is_none());
    }
    #[test]
    fn bad() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.save(json!({}));
        x.fail(READ, full());
    }
    #[test]
    fn usage() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.save(json!({"result":null}));
        assert_eq!(x.pass(READ, full())["usage"], json!({}));
    }
    #[test]
    fn gate() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "gate";
        assert_eq!(x.pass(READ, full())["status"], "terminal");
    }
    #[test]
    fn queued() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "no_shown";
        x.mark("a", "queued", None);
        assert!(x.pass(READ, full()).get("result").is_none());
    }
    #[test]
    fn running() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "no_shown";
        x.mark("a", "started", None);
        assert!(x.pass(READ, full()).get("result").is_none());
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "no_shown";
        x.mark("a", "unknown", None);
        assert!(x.pass(READ, full()).get("result").is_none());
    }
    #[test]
    fn steer() {
        let mut x = Test::new();
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "no_shown";
        x.mark("a", "terminal", Some("steering"));
        assert!(x.pass(READ, full()).get("result").is_none());
    }
}

mod publication_started {
    use super::*;
    #[test]
    fn completed() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.h.mode = "completed";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "completed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn interrupted() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.h.mode = "interrupted";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "interrupted");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn failed() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.h.mode = "failed";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "failed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn rejected() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.h.mode = "rejected";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "rejected");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn old() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.h.mode = "previous";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "started");
        assert!(r.get("result").is_none());
    }
    #[test]
    fn later() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.h.mode = "new_turn";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "started");
        assert!(r.get("result").is_none());
    }
    #[test]
    fn publishing() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.h.mode = "publishing";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "started");
        assert!(r["outcome"].is_null());
        assert!(r.get("result").is_none());
    }
    #[test]
    fn no_write() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        x.pass(READ, full());
        assert_eq!(row(&x.db, "a").status.as_str(), "started");
    }
    #[test]
    fn compact() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "started", None);
        let r = x.pass(READ, target());
        assert_eq!(r["status"], "terminal");
        assert!(r.get("usage").is_none());
    }
}

mod publication_unknown {
    use super::*;
    #[test]
    fn completed() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.h.mode = "completed";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "completed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn interrupted() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.h.mode = "interrupted";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "interrupted");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn failed() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.h.mode = "failed";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "failed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn rejected() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.h.mode = "rejected";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "rejected");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn old() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.h.mode = "previous";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "unknown");
        assert!(r.get("result").is_none());
    }
    #[test]
    fn later() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.h.mode = "new_turn";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "unknown");
        assert!(r.get("result").is_none());
    }
    #[test]
    fn publishing() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.h.mode = "publishing";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "started");
        assert!(r["outcome"].is_null());
        assert!(r.get("result").is_none());
    }
    #[test]
    fn no_write() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        x.pass(READ, full());
        assert_eq!(row(&x.db, "a").status.as_str(), "unknown");
    }
    #[test]
    fn compact() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "unknown", None);
        let r = x.pass(READ, target());
        assert_eq!(r["status"], "terminal");
        assert!(r.get("usage").is_none());
    }
}

mod publication_terminal {
    use super::*;
    #[test]
    fn completed() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "completed";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "completed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn interrupted() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "interrupted";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "completed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn failed() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "failed";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "completed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn rejected() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "rejected";
        let r = x.pass(READ, full());
        assert_eq!(r["outcome"], "completed");
        assert_eq!(r["result"]["final_response"], "private");
        assert_eq!(r["status"], "terminal");
    }
    #[test]
    fn old() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "previous";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "terminal");
        assert!(r.get("result").is_none());
    }
    #[test]
    fn later() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "new_turn";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "terminal");
        assert!(r.get("result").is_none());
    }
    #[test]
    fn publishing() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.h.mode = "publishing";
        let r = x.pass(READ, full());
        assert_eq!(r["status"], "started");
        assert!(r["outcome"].is_null());
        assert!(r.get("result").is_none());
    }
    #[test]
    fn no_write() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.pass(READ, full());
        assert_eq!(row(&x.db, "a").status.as_str(), "terminal");
    }
    #[test]
    fn compact() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        let r = x.pass(READ, target());
        assert_eq!(r["status"], "terminal");
        assert!(r.get("usage").is_none());
    }
}

mod publication_order {
    use super::*;
    #[test]
    fn queued() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        assert_eq!(x.pass(READ, full())["status"], "queued");
    }
    #[test]
    fn hidden() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("interrupted"));
        x.save(example());
        x.h.mode = "publishing";
        let r = x.pass(READ, full());
        assert!(r.get("result").is_none());
        assert_eq!(r["status"], "started");
    }
    #[test]
    fn transfer() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("interrupted"));
        x.db.execute(
            "INSERT INTO state_meta(key,value) VALUES('gateway.steer_evidence.v1.a',?)",
            [json!("consumed").to_string()],
        )
        .unwrap();
        x.h.mode = "publishing";
        assert!(x.pass(READ, full()).get("steer_evidence").is_none());
    }
    #[test]
    fn released() {
        let mut x = Test::new();
        x.h.shown = Some(example());
        x.mark("a", "terminal", Some("completed"));
        x.save(example());
        x.h.mode = "publishing";
        assert_eq!(x.pass(READ, full())["status"], "started");
        x.h.mode = "";
        assert_eq!(x.pass(READ, full())["status"], "terminal");
    }
}
