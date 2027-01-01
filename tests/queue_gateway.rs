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
            "paused" => r.handle.execution_state = ExecutionState::Waiting,
            "unknown" => r.handle.execution_state = ExecutionState::Unknown,
            "done" => r.handle.execution_state = ExecutionState::Terminal,
            "still" => r.handle.execution_state = ExecutionState::Idle,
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
struct Test {
    db: rusqlite::Connection,
    t: Transport,
    h: Owner,
    temp: Temp,
    transfers: SteerTransfers,
    limit: u64,
}
const EDIT: &str = "prompt.replace_queued";
const READ: &str = "prompt.receipt";
const STEER: &str = "prompt.steer_queued";
const NEXT: &str = "prompt.send_queued_next";
const RESUME: &str = "prompt.resume_queue";
fn sid() -> Value {
    json!({"session_id":"s"})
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
            temp,
            transfers: SteerTransfers::new(),
            limit: 128,
        }
    }
    fn call(&mut self, m: &str, p: Value) -> Value {
        let repo = SQLiteAdmissionRepository::new(&self.db);
        let mut q = queue(&repo);
        let stop = stopped();
        if self.h.mode == "gate" {
            q.gate = AdmissionGate::Refuse(&stop)
        }
        let cache = self.temp.0.join("cache");
        let retained = self.temp.0.join("retained");
        let mut host = WithQueue {
            host: &mut self.h,
            profile: "work",
            session: "s",
            queue: q,
            transfers: &mut self.transfers,
            capture: Some(AttachmentCapture {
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
        assert!(self.h.changes.is_empty());
        assert_queued(&self.db)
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
        let mut p = edit();
        p["attachments"] = json!([f]);
        p
    }
    fn edited(&self) -> AdmissionRecord {
        SQLiteAdmissionRepository::new(&self.db)
            .find("owner", "s", "new")
            .unwrap()
            .unwrap()
    }
}

mod edit_rpc {
    use super::*;
    #[test]
    fn wrong_session() {
        let mut x = Test::new();
        x.h.mode = "wrong_session";
        x.fail(EDIT, edit());
    }
    #[test]
    fn wrong_profile() {
        let mut x = Test::new();
        x.h.mode = "wrong_profile";
        x.fail(EDIT, edit());
    }
    #[test]
    fn epoch() {
        let mut x = Test::new();
        x.h.mode = "epoch";
        x.fail(EDIT, edit());
    }
    #[test]
    fn invalid() {
        let mut x = Test::new();
        x.h.mode = "invalid";
        x.fail(EDIT, edit());
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.mode = "missing";
        x.fail(EDIT, edit());
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.h.mode = "offline";
        x.fail(EDIT, edit());
    }
    #[test]
    fn gate() {
        let mut x = Test::new();
        x.h.mode = "gate";
        x.fail(EDIT, edit());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(EDIT, edit());
    }
    #[test]
    fn unbound() {
        let mut x = Test::new();
        let mut p = edit();
        p["session_id"] = json!("other");
        x.fail(EDIT, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = edit();
        p["principal_id"] = json!("owner");
        x.fail(EDIT, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = edit();
        p["authority_epoch"] = json!(4);
        x.fail(EDIT, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = edit();
        p["session_id"] = json!("");
        x.fail(EDIT, p);
    }
    #[test]
    fn missing_id() {
        let mut x = Test::new();
        let mut p = edit();
        p["session_id"] = json!(null);
        x.fail(EDIT, p);
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        let mut p = edit();
        p["admission_id"] = json!("unknown");
        x.fail(EDIT, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = edit();
        p["admission_id"] = json!("");
        x.fail(EDIT, p);
    }
    #[test]
    fn malformed() {
        let mut x = Test::new();
        let mut p = edit();
        p["admission_id"] = json!(12);
        x.fail(EDIT, p);
    }
}

mod priority_rpc {
    use super::*;
    #[test]
    fn wrong_session() {
        let mut x = Test::new();
        x.h.mode = "wrong_session";
        x.fail(NEXT, target());
    }
    #[test]
    fn wrong_profile() {
        let mut x = Test::new();
        x.h.mode = "wrong_profile";
        x.fail(NEXT, target());
    }
    #[test]
    fn epoch() {
        let mut x = Test::new();
        x.h.mode = "epoch";
        x.fail(NEXT, target());
    }
    #[test]
    fn invalid() {
        let mut x = Test::new();
        x.h.mode = "invalid";
        x.fail(NEXT, target());
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.mode = "missing";
        x.fail(NEXT, target());
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.h.mode = "offline";
        x.fail(NEXT, target());
    }
    #[test]
    fn gate() {
        let mut x = Test::new();
        x.h.mode = "gate";
        x.fail(NEXT, target());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(NEXT, target());
    }
    #[test]
    fn unbound() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!("other");
        x.fail(NEXT, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = target();
        p["principal_id"] = json!("owner");
        x.fail(NEXT, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = target();
        p["authority_epoch"] = json!(4);
        x.fail(NEXT, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!("");
        x.fail(NEXT, p);
    }
    #[test]
    fn missing_id() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!(null);
        x.fail(NEXT, p);
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("unknown");
        x.fail(NEXT, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("");
        x.fail(NEXT, p);
    }
    #[test]
    fn malformed() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!(12);
        x.fail(NEXT, p);
    }
}

mod steer_rpc {
    use super::*;
    #[test]
    fn wrong_session() {
        let mut x = Test::new();
        x.h.mode = "wrong_session";
        x.fail(STEER, target());
    }
    #[test]
    fn wrong_profile() {
        let mut x = Test::new();
        x.h.mode = "wrong_profile";
        x.fail(STEER, target());
    }
    #[test]
    fn epoch() {
        let mut x = Test::new();
        x.h.mode = "epoch";
        x.fail(STEER, target());
    }
    #[test]
    fn invalid() {
        let mut x = Test::new();
        x.h.mode = "invalid";
        x.fail(STEER, target());
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.mode = "missing";
        x.fail(STEER, target());
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.h.mode = "offline";
        x.fail(STEER, target());
    }
    #[test]
    fn gate() {
        let mut x = Test::new();
        x.h.mode = "gate";
        x.fail(STEER, target());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(STEER, target());
    }
    #[test]
    fn unbound() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!("other");
        x.fail(STEER, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = target();
        p["principal_id"] = json!("owner");
        x.fail(STEER, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = target();
        p["authority_epoch"] = json!(4);
        x.fail(STEER, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!("");
        x.fail(STEER, p);
    }
    #[test]
    fn missing_id() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!(null);
        x.fail(STEER, p);
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("unknown");
        x.fail(STEER, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("");
        x.fail(STEER, p);
    }
    #[test]
    fn malformed() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!(12);
        x.fail(STEER, p);
    }
}

mod resume_rpc {
    use super::*;
    #[test]
    fn wrong_session() {
        let mut x = Test::new();
        x.h.mode = "wrong_session";
        x.fail(RESUME, sid());
    }
    #[test]
    fn wrong_profile() {
        let mut x = Test::new();
        x.h.mode = "wrong_profile";
        x.fail(RESUME, sid());
    }
    #[test]
    fn epoch() {
        let mut x = Test::new();
        x.h.mode = "epoch";
        x.fail(RESUME, sid());
    }
    #[test]
    fn invalid() {
        let mut x = Test::new();
        x.h.mode = "invalid";
        x.fail(RESUME, sid());
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.mode = "missing";
        x.fail(RESUME, sid());
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.h.mode = "offline";
        x.fail(RESUME, sid());
    }
    #[test]
    fn gate() {
        let mut x = Test::new();
        x.h.mode = "gate";
        x.fail(RESUME, sid());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(RESUME, sid());
    }
    #[test]
    fn unbound() {
        let mut x = Test::new();
        let mut p = sid();
        p["session_id"] = json!("other");
        x.fail(RESUME, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = sid();
        p["principal_id"] = json!("owner");
        x.fail(RESUME, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = sid();
        p["authority_epoch"] = json!(4);
        x.fail(RESUME, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = sid();
        p["session_id"] = json!("");
        x.fail(RESUME, p);
    }
    #[test]
    fn missing_id() {
        let mut x = Test::new();
        let mut p = sid();
        p["session_id"] = json!(null);
        x.fail(RESUME, p);
    }
    #[test]
    fn unexpected() {
        let mut x = Test::new();
        let mut p = sid();
        p["admission_id"] = json!("a");
        x.fail(RESUME, p);
    }
}

mod receipt_rpc {
    use super::*;
    #[test]
    fn wrong_session() {
        let mut x = Test::new();
        x.h.mode = "wrong_session";
        x.fail(READ, target());
    }
    #[test]
    fn wrong_profile() {
        let mut x = Test::new();
        x.h.mode = "wrong_profile";
        x.fail(READ, target());
    }
    #[test]
    fn epoch() {
        let mut x = Test::new();
        x.h.mode = "epoch";
        x.fail(READ, target());
    }
    #[test]
    fn invalid() {
        let mut x = Test::new();
        x.h.mode = "invalid";
        x.fail(READ, target());
    }
    #[test]
    fn missing() {
        let mut x = Test::new();
        x.h.mode = "missing";
        x.fail(READ, target());
    }
    #[test]
    fn offline() {
        let mut x = Test::new();
        x.h.mode = "offline";
        x.fail(READ, target());
    }
    #[test]
    fn revoked() {
        let mut x = Test::new();
        x.h.revoked = true;
        x.fail(READ, target());
    }
    #[test]
    fn unbound() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!("other");
        x.fail(READ, p);
    }
    #[test]
    fn forged() {
        let mut x = Test::new();
        let mut p = target();
        p["principal_id"] = json!("owner");
        x.fail(READ, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = target();
        p["authority_epoch"] = json!(4);
        x.fail(READ, p);
    }
    #[test]
    fn blank() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!("");
        x.fail(READ, p);
    }
    #[test]
    fn missing_id() {
        let mut x = Test::new();
        let mut p = target();
        p["session_id"] = json!(null);
        x.fail(READ, p);
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("unknown");
        x.fail(READ, p);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("");
        x.fail(READ, p);
    }
    #[test]
    fn malformed() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!(12);
        x.fail(READ, p);
    }
}

mod status {
    use super::*;
    #[test]
    fn status() {
        let mut x = Test::new();
        assert_eq!(x.pass(READ, target())["status"], json!("queued"));
    }
    #[test]
    fn admission_id() {
        let mut x = Test::new();
        assert_eq!(x.pass(READ, target())["admission_id"], json!("a"));
    }
    #[test]
    fn sequence() {
        let mut x = Test::new();
        assert_eq!(x.pass(READ, target())["sequence"], json!(1));
    }
    #[test]
    fn outcome() {
        let mut x = Test::new();
        assert_eq!(x.pass(READ, target())["outcome"], json!(null));
    }
    #[test]
    fn authority_epoch() {
        let mut x = Test::new();
        assert_eq!(x.pass(READ, target())["authority_epoch"], json!(4));
    }
    #[test]
    fn execution_generation() {
        let mut x = Test::new();
        assert_eq!(x.pass(READ, target())["execution_generation"], json!(null));
    }
    #[test]
    fn session() {
        let mut x = Test::new();
        assert_eq!(
            x.pass(READ, target())["ref"],
            json!({"profile_id":"work","session_id":"s"})
        );
    }
    #[test]
    fn delegates() {
        let mut x = Test::new();
        let mut p = target();
        p["include_result"] = json!(true);
        x.pass(READ, p.clone());
        assert_eq!(x.h.calls, [p]);
    }
    #[test]
    fn compact() {
        let mut x = Test::new();
        let mut p = target();
        p["include_result"] = json!(false);
        x.pass(READ, p);
        assert!(x.h.calls.is_empty());
    }
    #[test]
    fn gate() {
        let mut x = Test::new();
        x.h.mode = "gate";
        x.pass(READ, target());
        assert!(x.h.changes.is_empty());
    }
    #[test]
    fn cancelled() {
        let mut x = Test::new();
        x.pass(EDIT, edit());
        assert_eq!(x.pass(READ, target())["outcome"], "cancelled");
    }
}

mod replace {
    use super::*;
    #[test]
    fn changed() {
        let mut x = Test::new();
        let v = x.pass(EDIT, edit());
        assert_eq!(
            x.h.changes,
            [QueueChange::Replaced {
                previous: "a".into(),
                current: v["admission_id"].as_str().unwrap().into()
            }]
        );
    }
    #[test]
    fn retry() {
        let mut x = Test::new();
        assert_eq!(x.pass(EDIT, edit()), x.pass(EDIT, edit()));
        assert_eq!(x.h.changes.len(), 1);
    }
    #[test]
    fn text() {
        let mut x = Test::new();
        x.pass(EDIT, edit());
        assert_eq!(x.edited().payload["text"], "edited");
    }
    #[test]
    fn conflict() {
        let mut x = Test::new();
        x.pass(EDIT, edit());
        let mut p = edit();
        p["text"] = json!("different");
        assert!(x.call(EDIT, p).get("error").is_some());
        assert_eq!(x.edited().payload["text"], "edited");
    }
    #[test]
    fn legacy() {
        let mut x = Test::new();
        let mut p = edit();
        p["request_id"] = json!("id");
        x.fail(EDIT, p);
    }
    #[test]
    fn empty_text() {
        let mut x = Test::new();
        let mut p = edit();
        p["text"] = json!(" ");
        x.fail(EDIT, p);
    }
    #[test]
    fn invalid_id() {
        let mut x = Test::new();
        let mut p = edit();
        p["submission_id"] = json!("");
        x.fail(EDIT, p);
    }
    #[test]
    fn same_id() {
        let mut x = Test::new();
        let mut p = edit();
        p["submission_id"] = json!("input-a");
        x.fail(EDIT, p);
    }
    #[test]
    fn surface() {
        let mut x = Test::new();
        let mut p = edit();
        p["surface"] = json!("server");
        x.fail(EDIT, p);
    }
    #[test]
    fn forged_profile() {
        let mut x = Test::new();
        let mut p = edit();
        p["profile"] = json!("other");
        x.fail(EDIT, p);
    }
    #[test]
    fn injected() {
        let mut x = Test::new();
        let mut p = edit();
        p["payload"] = json!({});
        x.fail(EDIT, p);
    }
    #[test]
    fn attachments() {
        let mut x = Test::new();
        let mut p = edit();
        p["attachments"] = json!([]);
        x.fail(EDIT, p);
    }
    #[test]
    fn bad_quote() {
        let mut x = Test::new();
        let mut p = edit();
        p["reply_to"] = json!(true);
        x.fail(EDIT, p);
    }
}

mod deliver {
    use super::*;
    #[test]
    fn message() {
        let mut x = Test::new();
        x.pass(STEER, target());
        assert_eq!(x.h.messages, ["first"]);
    }
    #[test]
    fn notify() {
        let mut x = Test::new();
        x.pass(STEER, target());
        assert_eq!(
            x.h.changes,
            [QueueChange::Steered {
                admission: "a".into(),
                generation: 3
            }]
        );
    }
    #[test]
    fn receipt() {
        let mut x = Test::new();
        assert_eq!(x.pass(STEER, target()), x.pass(READ, target()));
    }
    #[test]
    fn replay() {
        let mut x = Test::new();
        x.pass(STEER, target());
        x.pass(STEER, target());
        assert_eq!(x.h.messages.len(), 1);
        assert_eq!(x.h.changes.len(), 1);
    }
    #[test]
    fn lost() {
        let mut x = Test::new();
        x.h.mode = "lost";
        assert!(x.call(STEER, target()).get("error").is_some());
        x.pass(STEER, target());
        assert!(x.h.changes.is_empty());
        assert_eq!(x.h.messages.len(), 1);
    }
    #[test]
    fn refused() {
        let mut x = Test::new();
        x.h.mode = "refused";
        x.fail(STEER, target());
        assert!(x.transfers.is_empty());
    }
    #[test]
    fn idle() {
        let mut x = Test::new();
        x.h.mode = "idle";
        x.fail(STEER, target());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn retry() {
        let mut x = Test::new();
        x.h.mode = "refused";
        x.fail(STEER, target());
        x.h.mode = "";
        x.pass(STEER, target());
        assert_eq!(x.h.messages.len(), 2);
    }
    #[test]
    fn path() {
        let mut x = Test::new();
        let msg = "/tmp/report.pdf";
        x.db.execute(
            "UPDATE session_admissions SET payload_json=? WHERE admission_id='a'",
            [json!({"text":msg}).to_string()],
        )
        .unwrap();
        x.pass(STEER, target());
        assert_eq!(x.h.messages, [msg]);
    }
    #[test]
    fn japanese() {
        let mut x = Test::new();
        let msg = "続けて";
        x.db.execute(
            "UPDATE session_admissions SET payload_json=? WHERE admission_id='a'",
            [json!({"text":msg}).to_string()],
        )
        .unwrap();
        x.pass(STEER, target());
        assert_eq!(x.h.messages, [msg]);
    }
    #[test]
    fn multiline() {
        let mut x = Test::new();
        let msg = "line\nnext";
        x.db.execute(
            "UPDATE session_admissions SET payload_json=? WHERE admission_id='a'",
            [json!({"text":msg}).to_string()],
        )
        .unwrap();
        x.pass(STEER, target());
        assert_eq!(x.h.messages, [msg]);
    }
    #[test]
    fn spaces() {
        let mut x = Test::new();
        let msg = "  test  ";
        x.db.execute(
            "UPDATE session_admissions SET payload_json=? WHERE admission_id='a'",
            [json!({"text":msg}).to_string()],
        )
        .unwrap();
        x.pass(STEER, target());
        assert_eq!(x.h.messages, [msg]);
    }
    #[test]
    fn command() {
        let mut x = Test::new();
        x.db.execute(
            "UPDATE session_admissions SET payload_json=? WHERE admission_id='a'",
            [json!({"text":"/help"}).to_string()],
        )
        .unwrap();
        x.fail(STEER, target());
        assert!(x.h.messages.is_empty());
    }
}

mod ordering {
    use super::*;
    #[test]
    fn same() {
        let mut x = Test::new();
        x.h.mode = "";
        x.pass(NEXT, target());
        assert_eq!(
            x.h.changes,
            [QueueChange::SentNext {
                admission: "a".into(),
                resume: true,
                interrupt: Some("live".into())
            }]
        );
    }
    #[test]
    fn stop() {
        let mut x = Test::new();
        x.h.mode = "stop";
        x.pass(NEXT, target());
        assert_eq!(
            x.h.changes,
            [QueueChange::SentNext {
                admission: "a".into(),
                resume: false,
                interrupt: None
            }]
        );
    }
    #[test]
    fn generation() {
        let mut x = Test::new();
        x.h.mode = "generation";
        x.pass(NEXT, target());
        assert_eq!(
            x.h.changes,
            [QueueChange::SentNext {
                admission: "a".into(),
                resume: true,
                interrupt: None
            }]
        );
    }
    #[test]
    fn switch() {
        let mut x = Test::new();
        x.h.mode = "switch";
        x.pass(NEXT, target());
        assert_eq!(
            x.h.changes,
            [QueueChange::SentNext {
                admission: "a".into(),
                resume: true,
                interrupt: None
            }]
        );
    }
    #[test]
    fn idle() {
        let mut x = Test::new();
        x.h.mode = "idle";
        x.pass(NEXT, target());
        assert_eq!(
            x.h.changes,
            [QueueChange::SentNext {
                admission: "a".into(),
                resume: true,
                interrupt: None
            }]
        );
    }
    #[test]
    fn running() {
        let mut x = Test::new();
        let mut p = target();
        p["admission_id"] = json!("live");
        x.pass(NEXT, p);
        assert!(x.h.changes.is_empty());
    }
    #[test]
    fn held() {
        let mut x = Test::new();
        hold(&x.db);
        x.pass(RESUME, sid());
        assert_eq!(x.h.changes, [QueueChange::Resumed { stored: true }]);
    }
    #[test]
    fn empty() {
        let mut x = Test::new();
        x.pass(RESUME, sid());
        assert_eq!(x.h.changes, [QueueChange::Resumed { stored: false }]);
    }
    #[test]
    fn stopped_again() {
        let mut x = Test::new();
        x.h.mode = "stop";
        x.pass(RESUME, sid());
        assert!(x.h.changes.is_empty());
    }
    #[test]
    fn revision() {
        let mut x = Test::new();
        assert_eq!(x.pass(RESUME, sid())["revision"], 9);
    }
    #[test]
    fn execution() {
        let mut x = Test::new();
        assert_eq!(x.pass(RESUME, sid())["execution_generation"], 3);
    }
    #[test]
    fn after() {
        let mut x = Test::new();
        assert_eq!(x.pass(NEXT, target()), x.pass(READ, target()));
    }
}

mod media {
    use super::*;
    #[test]
    fn stored() {
        let mut x = Test::new();
        let mut p = x.media();
        x.pass(EDIT, p.take());
        assert_eq!(
            x.edited().payload["attachments_v1"]["media_types"],
            json!(["image/gif"])
        );
    }
    #[test]
    fn retained() {
        let mut x = Test::new();
        let mut p = x.media();
        x.pass(EDIT, p.take());
        assert_eq!(
            x.edited().payload["attachments_v1"]["media"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn repeat() {
        let mut x = Test::new();
        let mut p = x.media();
        let a = x.pass(EDIT, p.clone());
        assert_eq!(a, x.pass(EDIT, p.take()));
        assert_eq!(x.h.changes.len(), 1);
    }
    #[test]
    fn limit() {
        let mut x = Test::new();
        let mut p = x.media();
        x.limit = 5;
        x.fail(EDIT, p.take());
    }
    #[test]
    fn disabled() {
        let mut x = Test::new();
        let mut p = x.media();
        x.limit = 0;
        x.fail(EDIT, p.take());
    }
    #[test]
    fn implicit() {
        let mut x = Test::new();
        let mut p = x.media();
        p.as_object_mut().unwrap().remove("attachments");
        x.pass(EDIT, p);
        assert!(!x.edited().payload.contains_key("attachments_v1"));
    }
    #[test]
    fn composer() {
        let mut x = Test::new();
        let mut p = x.media();
        x.pass(EDIT, p.take());
        x.pass(
            "prompt.submit",
            json!({"session_id":"s","text":"next","submission_id":"b"}),
        );
        assert_eq!(x.h.calls[0]["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn duplicate() {
        let mut x = Test::new();
        let mut p = x.media();
        let f = p["attachments"][0].clone();
        p["attachments"] = json!([f, f]);
        x.pass(EDIT, p);
        assert_eq!(
            x.edited().payload["attachments_v1"]["media_types"],
            json!(["image/gif", "image/gif"])
        );
    }
    #[test]
    fn mime() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["mime"] = json!("image/png");
        x.fail(EDIT, p);
    }
    #[test]
    fn unsafe_path() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["path"] = json!("../file");
        x.fail(EDIT, p);
    }
    #[test]
    fn relative() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["path"] = json!("local.gif");
        x.fail(EDIT, p);
    }
    #[test]
    fn extra() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["name"] = json!("file");
        x.fail(EDIT, p);
    }
    #[test]
    fn no_path() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["path"] = json!(null);
        x.fail(EDIT, p);
    }
    #[test]
    fn no_mime() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["mime"] = json!(null);
        x.fail(EDIT, p);
    }
    #[test]
    fn type_pdf() {
        let mut x = Test::new();
        let mut p = x.media();
        p["attachments"][0]["mime"] = json!("application/pdf");
        x.fail(EDIT, p);
    }
}

mod state_fence {
    use super::*;
    #[test]
    fn paused() {
        let mut x = Test::new();
        x.h.mode = "paused";
        x.fail(STEER, target());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn paused_replay() {
        let mut x = Test::new();
        let v = x.pass(STEER, target());
        x.h.mode = "paused";
        assert_eq!(x.pass(STEER, target()), v);
        assert_eq!(x.h.messages.len(), 1);
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        x.h.mode = "unknown";
        x.fail(STEER, target());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn unknown_replay() {
        let mut x = Test::new();
        let v = x.pass(STEER, target());
        x.h.mode = "unknown";
        assert_eq!(x.pass(STEER, target()), v);
        assert_eq!(x.h.messages.len(), 1);
    }
    #[test]
    fn done() {
        let mut x = Test::new();
        x.h.mode = "done";
        x.fail(STEER, target());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn done_replay() {
        let mut x = Test::new();
        let v = x.pass(STEER, target());
        x.h.mode = "done";
        assert_eq!(x.pass(STEER, target()), v);
        assert_eq!(x.h.messages.len(), 1);
    }
    #[test]
    fn still() {
        let mut x = Test::new();
        x.h.mode = "still";
        x.fail(STEER, target());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn still_replay() {
        let mut x = Test::new();
        let v = x.pass(STEER, target());
        x.h.mode = "still";
        assert_eq!(x.pass(STEER, target()), v);
        assert_eq!(x.h.messages.len(), 1);
    }
}
fn evidence(db: &rusqlite::Connection, v: &str) {
    db.execute(
        "INSERT INTO state_meta(key,value) VALUES('gateway.steer_evidence.v1.a',?)",
        [json!(v).to_string()],
    )
    .unwrap();
    db.execute("UPDATE session_admissions SET status='terminal',outcome='interrupted',generation=3 WHERE admission_id='a'",[]).unwrap();
}

mod evidence_rpc {
    use super::*;
    #[test]
    fn consumed() {
        let mut x = Test::new();
        evidence(&x.db, "consumed");
        assert_eq!(x.pass(READ, target())["steer_evidence"], "consumed");
        assert!(x.call(STEER, target()).get("error").is_some());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn needs_confirmation() {
        let mut x = Test::new();
        evidence(&x.db, "needs_confirmation");
        assert_eq!(
            x.pass(READ, target())["steer_evidence"],
            "needs_confirmation"
        );
        assert!(x.call(STEER, target()).get("error").is_some());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn unknown() {
        let mut x = Test::new();
        evidence(&x.db, "unknown");
        assert_eq!(x.pass(READ, target())["steer_evidence"], "unknown");
        assert!(x.call(STEER, target()).get("error").is_some());
        assert!(x.h.messages.is_empty());
    }
    #[test]
    fn future() {
        let mut x = Test::new();
        evidence(&x.db, "future");
        assert_eq!(x.pass(READ, target())["steer_evidence"], "unknown");
        assert!(x.call(STEER, target()).get("error").is_some());
        assert!(x.h.messages.is_empty());
    }
}

mod evidence_refusal {
    use super::*;
    #[test]
    fn consumed() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        evidence(&db, "consumed");
        let e = q
            .steer_queued(
                &a,
                &target(),
                3,
                &mut SteerTransfers::new(),
                |_, _, _, _| panic!(),
            )
            .err()
            .unwrap();
        assert_eq!(e.reason, "admission_started");
        assert_eq!(e.field.as_deref(), Some("admission_id"));
        assert!(e.detail.unwrap().starts_with("steer_evidence=consumed:"));
    }
    #[test]
    fn needs_confirmation() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        evidence(&db, "needs_confirmation");
        let e = q
            .steer_queued(
                &a,
                &target(),
                3,
                &mut SteerTransfers::new(),
                |_, _, _, _| panic!(),
            )
            .err()
            .unwrap();
        assert_eq!(e.reason, "admission_started");
        assert_eq!(e.field.as_deref(), Some("admission_id"));
        assert!(e
            .detail
            .unwrap()
            .starts_with("steer_evidence=needs_confirmation:"));
    }
    #[test]
    fn unknown() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        evidence(&db, "unknown");
        let e = q
            .steer_queued(
                &a,
                &target(),
                3,
                &mut SteerTransfers::new(),
                |_, _, _, _| panic!(),
            )
            .err()
            .unwrap();
        assert_eq!(e.reason, "admission_started");
        assert_eq!(e.field.as_deref(), Some("admission_id"));
        assert!(e.detail.unwrap().starts_with("steer_evidence=unknown:"));
    }
    #[test]
    fn future() {
        let db = database();
        let repo = SQLiteAdmissionRepository::new(&db);
        let q = queue(&repo);
        let a = actor();
        original(&db);
        evidence(&db, "future");
        let e = q
            .steer_queued(
                &a,
                &target(),
                3,
                &mut SteerTransfers::new(),
                |_, _, _, _| panic!(),
            )
            .err()
            .unwrap();
        assert_eq!(e.reason, "admission_started");
        assert_eq!(e.field.as_deref(), Some("admission_id"));
        assert!(e.detail.unwrap().starts_with("steer_evidence=unknown:"));
    }
}
