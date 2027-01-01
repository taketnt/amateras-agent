#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    gateway::session_server_requests::{Scope, ServerRequests},
    hermes_cli::projects_db,
    tui_gateway::{
        method_ctx::Clarifications,
        methods_config::ProfilePreferences,
        methods_projects::Projects,
        prompt_attachments::{AttachmentScope, SessionFiles, WithAttachments},
    },
};
use client::*;
use fixture::{json, root, Value};
use std::sync::Mutex;
use temp::Temp;
fn project_db() -> rusqlite::Connection {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    projects_db::init_db(&mut db).unwrap();
    db
}
fn attachments<'a, H>(
    host: &'a mut H,
    files: &'a SessionFiles,
    id: &'a str,
) -> WithAttachments<'a, H> {
    WithAttachments {
        host,
        scope: AttachmentScope {
            session: id,
            profile: "work",
            files,
            installation: "install",
            siblings: &[],
            picked: Default::default(),
            moving_workspace: false,
        },
    }
}
use amateras_agent::tui_gateway::{method_ctx::Outgoing, server_requests::Answer};
use std::cell::RefCell;
struct Probe {
    calls: RefCell<Vec<String>>,
    reject: bool,
    scope: Scope,
    requests: Mutex<ServerRequests>,
}
impl Probe {
    fn record(&self, a: &AuthorityConnection, name: &str, p: &Value) -> ControlResult {
        assert_eq!(a.subject(), "owner");
        assert_eq!(a.profile(), "work");
        assert_eq!(p, &payload());
        self.calls.borrow_mut().push(name.into());
        if self.reject {
            return Err(AuthorityRefusal::new("revoked"));
        }
        Ok(json!({"method":name,"echo":p}))
    }
}
fn payload() -> Value {
    json!({"session_id":root(),"text":"入力","nonce":[24,7]})
}
impl Handler for Probe {
    fn owns(&self, _: &AuthorityConnection, s: &str) -> bool {
        s == root()
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        assert_eq!(s, root());
        self.record(a, "owner", &payload()).map(drop)
    }
    fn session_job(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.record(a, m, p)
    }
    fn reload_skills(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        self.record(a, "skills.reload", p)
    }
    fn reload_mcp(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult {
        self.record(a, "reload.mcp", p)
    }
    fn approval_replay(&mut self, a: &AuthorityConnection, p: &Value, ack: bool) -> ControlResult {
        self.record(
            a,
            if ack {
                "approval.received"
            } else {
                "approval.pending"
            },
            p,
        )
    }
    fn import_sessions(&mut self, a: &AuthorityConnection, p: &Value) -> Option<ControlResult> {
        Some(self.record(a, "import", p))
    }
    fn can_replay_delete(&self, a: &AuthorityConnection, p: &Value) -> bool {
        self.record(a, "delete", p).is_ok()
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.record(a, "activity", p).map(drop)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        self.record(a, m, &payload()).is_ok()
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        assert_eq!(m, "custom");
        self.record(a, m, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, r: Answer) {
        assert_eq!(
            (r.session, r.method, r.id),
            (root(), "request".into(), "one".into())
        );
        let _ = self.record(a, "answer", &r.result.unwrap());
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.record(a, "out", &payload()).ok()?;
        Some(Outgoing::Event {
            session: root(),
            sequence: 91,
            name: "update".into(),
            payload: payload(),
        })
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.record(a, "batch", &payload()).ok()?;
        Some(Clarifications {
            scope: &self.scope,
            requests: &self.requests,
            transport: 82,
        })
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.record(a, m, p)
    }
}
fn check(h: &mut impl Handler, name: &str, reject: bool) {
    let a = &actor(&["read", "submit", "control"]);
    let p = &payload();
    let ok = !reject;
    let result = match name {
        "skills.reload" => h.reload_skills(a, p),
        "reload.mcp" => h.reload_mcp(a, p),
        "approval.pending" | "approval.received" => {
            h.approval_replay(a, p, name == "approval.received")
        }
        "import" => h.import_sessions(a, p).unwrap(),
        "delete" => return assert_eq!(h.can_replay_delete(a, p), ok),
        "accepts" => return assert_eq!(h.accepts(a, name), ok),
        "custom" => h.call(a, name, p),
        "config.get" => h.profile_preference(a, name, p),
        "owner" => {
            assert!(h.owns(a, &root()));
            assert!(!h.owns(a, "other"));
            assert!(h.owner(a, "").is_err());
            return assert_eq!(h.owner(a, &root()).is_ok(), ok);
        }
        "activity" => return assert_eq!(h.activity(a, p).is_ok(), ok),
        "answer" => {
            return h.answer(
                a,
                Answer {
                    session: root(),
                    method: "request".into(),
                    id: "one".into(),
                    result: Some(payload()),
                },
            )
        }
        "batch" => {
            return assert_eq!(
                h.clarifications(a)
                    .map(|b| (b.transport, b.scope.session.clone())),
                ok.then(|| (82, root()))
            )
        }
        "out" => {
            return match h.next_outgoing(a) {
                Some(Outgoing::Event {
                    session,
                    sequence,
                    name,
                    payload,
                }) if ok => assert_eq!(
                    (session, sequence, name, payload),
                    (root(), 91, "update".into(), p.clone())
                ),
                None if reject => (),
                _ => panic!("unexpected outgoing event"),
            }
        }
        _ => h.session_job(a, name, p),
    };
    if reject {
        assert_eq!(result.unwrap_err().reason, "revoked")
    } else {
        assert_eq!(result.unwrap(), json!({"method":name,"echo":p}))
    }
}
fn exercise(name: &str, reject: bool, reverse: bool) {
    let mut leaf = Probe {
        calls: RefCell::default(),
        reject,
        scope: Scope {
            profile: "work".into(),
            session: root(),
            stream_generation: 5,
        },
        requests: Mutex::default(),
    };
    let temp = Temp::new();
    let id = root();
    let files = SessionFiles::new(&temp.0, &temp.0).unwrap();
    let mut db = project_db();
    let project = Projects::new(&mut db, "owner", "/work", false).unwrap();
    let config = ProfilePreferences::new("owner", "work", &temp.0).unwrap();
    if reverse {
        let mut h = project.mount(&mut leaf);
        let mut h = attachments(&mut h, &files, &id);
        if name == "config.get" {
            check(&mut h, name, reject)
        } else {
            check(&mut config.mount(&mut h), name, reject)
        }
    } else if name == "config.get" {
        check(
            &mut project.mount(&mut attachments(&mut leaf, &files, &id)),
            name,
            reject,
        )
    } else {
        let mut h = config.mount(&mut leaf);
        let mut h = project.mount(&mut h);
        check(&mut attachments(&mut h, &files, &id), name, reject)
    }
    assert_eq!(leaf.calls.into_inner(), [name]);
}
macro_rules! routes{
    ($($case:ident=>$name:literal),*)=>{$(mod $case{
        #[test]fn forwarded(){super::exercise($name,false,false)}
        #[test]fn refused(){super::exercise($name,true,false)}
        #[test]fn reversed(){super::exercise($name,false,true)}
        #[test]fn reversed_refusal(){super::exercise($name,true,true)}
    })*}
}
routes!(
    skills=>"skills.reload",mcp=>"reload.mcp",list=>"process.list",stop=>"process.stop",kill=>"process.kill",
    children=>"subagent.list",tail=>"subagent.tail",interrupt=>"subagent.interrupt",steer=>"subagent.steer",
    pending=>"approval.pending",received=>"approval.received",imports=>"import",deletion=>"delete",activity=>"activity",
    admission=>"accepts",generic=>"custom",ownership=>"owner",answer=>"answer",frames=>"out",clarify=>"batch",preferences=>"config.get"
);

#[test]
fn unmounted_dedicated_routes_stay_closed() {
    let a = &actor(&["read", "control"]);
    let mut h = Host::default();
    let p = &payload();
    for result in [
        h.reload_mcp(a, p),
        h.reload_skills(a, p),
        h.approval_replay(a, p, true),
        h.approval_replay(a, p, false),
        h.session_job(a, "process.list", p),
    ] {
        assert_eq!(result.unwrap_err().reason, "unknown_method")
    }
    assert!(h.import_sessions(a, p).is_none());
    assert!(!h.can_replay_delete(a, p));
    assert!(h.clarifications(a).is_none());
    assert!(h.next_outgoing(a).is_none());
    assert!(h.profile_preference(a, "config.get", &json!({})).is_err());
}
