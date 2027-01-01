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
#[path = "transfer/jobs.rs"]
pub mod jobs;
#[path = "transfer/reset.rs"]
pub mod reset;
#[path = "transfer/skill_tree.rs"]
pub mod tree;
use amateras_agent::{
    gateway::session_pending_controls::{PendingControls, Response},
    tools::registry::{Names, ToolRegistry},
    tui_gateway::{
        command_discovery::Catalog,
        method_ctx::{PromptResolver, WithDiscovery, WithJobs, WithPrompts},
        methods_tools::{Discovery, LiveSkills, SkillOwner, SkillScope},
    },
};
use jobs::{child, row, Work};
use std::cell::Cell;
struct Runtime<'a>(&'a Cell<bool>);
impl Handler for Runtime<'_> {
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        a.subject() == "owner" && s == root()
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        if self.0.get() || !self.owns(a, s) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
        true
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        assert_eq!(
            m, "session.resume",
            "dedicated request leaked to generic dispatch"
        );
        let mut out = Host::default().call(a, m, p)?;
        out["execution_generation"] = json!(3);
        Ok(out)
    }
}
struct Resolver;
impl PromptResolver for Resolver {
    fn current(&self, s: &Scope, g: i64) -> bool {
        s.session == root() && s.profile == "work" && g == 3
    }
    fn pending(&self, id: &str) -> bool {
        id == "remote"
    }
    fn resolve(
        &mut self,
        _: &str,
        _: &str,
        _: i64,
        _: &str,
        _: Response<'_>,
    ) -> ControlResult<bool> {
        panic!("receipt must not answer the prompt")
    }
}
fn skill_scope() -> SkillScope {
    SkillScope {
        subject: "owner".into(),
        profile: "work".into(),
        session: root(),
        generation: 3,
        platform: "tui".into(),
        project: None,
    }
}
struct Source(tree::Tree);
impl SkillOwner for Source {
    fn current(&self, s: &SkillScope) -> bool {
        s == &skill_scope()
    }
    fn inputs(&mut self, _: &SkillScope) -> ControlResult<tree::SkillInputs> {
        Ok(self.0.inputs())
    }
}
fn work() -> Work {
    let mut w = Work::new(
        0,
        vec![row("proc_1234", &root(), &reset::route(), false)],
        "",
    );
    w.owner.records.push(child("nested", &root()));
    w.owner.bytes = b"tail text".to_vec();
    w
}
fn args(m: &str) -> Value {
    let mut p = json!({"session_id":root()});
    match m {
        "process.kill" => p["process_id"] = json!("proc_1234"),
        "subagent.interrupt" | "subagent.tail" | "subagent.steer" => {
            p["subagent_id"] = json!("nested");
            if m == "subagent.steer" {
                p["text"] = json!("hello")
            }
        }
        "approval.received" => p["request_id"] = json!("remote"),
        "file.attach" => {
            p["name"] = json!("note.txt");
            p["data_url"] = json!("data:text/plain;base64,YQ==")
        }
        "config.get" => p["key"] = json!("theme"),
        _ => (),
    }
    p
}
fn success(t: &mut Transport, h: &mut impl Handler, m: &str, p: Value) -> Value {
    let mut r = rpc(t, h, m, p);
    assert!(r.get("result").is_some(), "{m} {r}");
    r["result"].take()
}
fn combined(method: &str, mode: &str) {
    let mut t = link();
    let temp = Temp::new();
    let files = SessionFiles::new(&temp.0, &temp.0).unwrap();
    let mut db = project_db();
    let id = root();
    let revoked = Cell::new(false);
    let mut base = Runtime(&revoked);
    let mut w = work();
    let mut job = WithJobs {
        host: &mut base,
        jobs: w.scope(),
    };
    let mut prompts = PendingControls::new(&id, 3).unwrap();
    prompts
        .register(
            &json!({"request_id":"remote","command":"run","description":"review"}),
            None,
            10.,
            Value::clone,
        )
        .unwrap();
    let scope = Scope {
        profile: "work".into(),
        session: id.clone(),
        stream_generation: 5,
    };
    let mut prompt = WithPrompts {
        host: &mut job,
        resolver: &mut Resolver,
        prompts: &mut prompts,
        now: 11.,
        batches: Clarifications {
            scope: &scope,
            transport: 1,
            requests: &Mutex::<ServerRequests>::default(),
        },
    };
    let catalog = Catalog::default();
    let names = Names::new();
    let registry = ToolRegistry::default();
    let mut source = Source(tree::Tree::default());
    source.0.add("skills/first", "first_step");
    let mut live = LiveSkills::new(skill_scope(), Catalog::default()).unwrap();
    let discovery = Discovery::new(
        "owner",
        "work",
        Some(&id),
        &catalog,
        &registry,
        &names,
        &names,
    )
    .with_skills(&mut live, &mut source)
    .unwrap();
    let mut discovery = WithDiscovery::new(&mut prompt, discovery);
    let mut prefs = ProfilePreferences::new("owner", "work", &temp.0)
        .unwrap()
        .mount(&mut discovery);
    let mut project = Projects::new(&mut db, "owner", "/work", false)
        .unwrap()
        .mount(&mut prefs);
    let mut h = attachments(&mut project, &files, &id);
    if mode != "detached" {
        success(&mut t, &mut h, "session.resume", args("session.resume"));
    }
    if mode == "chain" {
        success(&mut t, &mut h, "config.get", json!({"key":"theme"}));
        let mut send = |m: &str| success(&mut t, &mut h, m, args(m));
        assert_eq!(
            send("process.list")["processes"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            send("approval.pending")["approvals"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(send("skills.reload")["result"]["total"], 1);
        assert!(send("commands.catalog")["skills"]["/first-step"].is_object());
        assert_eq!(send("subagent.steer")["status"], "queued");
        assert_eq!(send("approval.received")["acknowledged"], true);
        assert!(send("file.attach")["ref_text"].is_string());
        assert_eq!(w.owner.events, ["steer:nested:hello"]);
        return;
    }
    revoked.set(mode == "revoked");
    let mut p = args(method);
    match mode {
        "foreign" => p["session_id"] = json!("different"),
        "wrong_profile" => p["profile"] = json!("other"),
        _ => (),
    }
    let r = rpc(&mut t, &mut h, method, p);
    if mode == "ok" {
        assert!(r["result"].is_object(), "{method} {r}");
        assert!(!r.to_string().contains("sensitive"));
        assert!(!r.to_string().contains("secret"));
    } else {
        assert!(r.get("error").is_some(), "{mode} {method} {r}");
        assert!(w.owner.events.is_empty());
        assert!(w.log.borrow().is_empty());
        assert_eq!(live.revision(), 0);
    }
}
#[test]
fn one_transport_seven_layers() {
    combined("", "chain")
}
macro_rules! mounted{
    ($($case:ident=>$m:literal),*)=>{$(mod $case{
        #[test]fn works(){super::combined($m,"ok")}
        #[test]fn revoked(){super::combined($m,"revoked")}
        #[test]fn detached(){super::combined($m,"detached")}
        #[test]fn wrong_profile(){super::combined($m,"wrong_profile")}
        #[test]fn foreign(){super::combined($m,"foreign")}
    })*}
}
mounted!(processes=>"process.list",kill=>"process.kill",stop=>"process.stop",children=>"subagent.list",
tail=>"subagent.tail",steer=>"subagent.steer",interrupt=>"subagent.interrupt",skills=>"skills.reload",
pending=>"approval.pending",received=>"approval.received",attach=>"file.attach");

fn two_registries(method: &str, shadow: bool) {
    let mut first = work();
    let mut second = work();
    let mut base = Host::default();
    let mut inner = WithJobs {
        host: &mut base,
        jobs: first.scope(),
    };
    let mut jobs = second.scope();
    if shadow {
        jobs.subject = "another"
    } else {
        jobs.session = "another"
    }
    let mut h = WithJobs {
        host: &mut inner,
        jobs,
    };
    let r = h.session_job(&actor(&["read", "control"]), method, &args(method));
    if shadow {
        assert_eq!(r.unwrap_err().reason, "permission_denied");
        assert!(first.owner.events.is_empty());
        assert!(first.log.borrow().is_empty());
    } else {
        assert!(r.is_ok(), "{r:?}");
        assert!(!first.owner.events.is_empty() || !first.log.borrow().is_empty())
    }
    assert!(second.owner.events.is_empty());
    assert!(second.log.borrow().is_empty())
}
#[test]
fn route_to_correct_child() {
    two_registries("subagent.steer", false)
}
#[test]
fn route_to_correct_registry() {
    two_registries("process.kill", false)
}
#[test]
fn no_child_fallback_on_denial() {
    two_registries("subagent.interrupt", true)
}
#[test]
fn no_process_fallback_on_denial() {
    two_registries("process.kill", true)
}
