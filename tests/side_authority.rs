use amateras_agent::gateway::{
    session_contract::AuthorityRefusal,
    session_controls::AuthorityConnection,
    session_runtime_workers::RuntimeWorkers,
    session_tui_side::{admit, SidePolicy, SideQueue, SideTask},
};
use amateras_agent::tui_gateway::side_attachments::{check_session_files, parse_side_attachments};
use serde_json::{json, Value};
#[path = "transfer/temp.rs"]
mod temp;
use std::fs;
use temp::Temp;
fn actor() -> AuthorityConnection {
    let mut a =
        AuthorityConnection::new("work", "here", &json!({"user_id":"owner"}), false).unwrap();
    for sid in ["s", "other"] {
        a.attach(sid, 0, |_, _, _| true).unwrap();
    }
    a
}

fn task(
    a: &AuthorityConnection,
    r: &RuntimeWorkers,
    method: &str,
    p: &Value,
) -> Result<SideTask, AuthorityRefusal> {
    admit(
        a,
        p,
        method,
        3,
        r,
        |_, t, _| Ok((format!("expanded {t}"), vec!["file".into()])),
        |_, _, _| true,
    )
}
fn units(r: &RuntimeWorkers) -> Vec<Value> {
    r.uncounted_runtime_work_units("work", 42, &Default::default())
}
struct Deny;
impl SidePolicy for Deny {
    fn allows(&self, _: &AuthorityConnection, _: &str, _: &str) -> bool {
        false
    }
}

mod question_refusals {
    use super::*;
    #[test]
    fn forbid_unknown() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","unknown":"x"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_role() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","role":"admin"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_user_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","user_id":"other"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_provider() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","provider":"p"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_api_key() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","api_key":"key"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_base_url() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","base_url":"site"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_model() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","model":"m"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_task_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","task_id":"id"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_parent() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","parent":"parent"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_profile_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile_id":"work"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_history() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","history":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","session":"s"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_cwd() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","cwd":"dir"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_context() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","context":"c"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_url() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","url":"local"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_question() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","question":"why"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_input_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","input_id":"i"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_submission_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","submission_id":"j"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_queued() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","queued":false});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_tools() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","tools":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_generation() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","generation":2});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_capabilities() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","capabilities":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_files() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","files":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_attachment() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachment":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_runtime() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","runtime":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_token() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","token":"abc"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn empty() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":""});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn blank() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":" \t\n"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn null_text() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":null});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn array() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn number() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":3});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn object() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn flag() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":true});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn wrong_profile() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile":"wrong"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn null_profile() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile":null});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn profile_number() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile":4});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn unknown_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"no","text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn empty_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"","text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn blank_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":" ","text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn null_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":null,"text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn list_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":[],"text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn bad_media() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":"x"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn media_map() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn media_flag() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":false});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn media_number() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":4});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
}

mod question_lifetime {
    use super::*;
    #[test]
    fn method() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        assert_eq!(job.request()["method"], "prompt.btw");
    }
    #[test]
    fn expanded() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        assert_eq!(job.request()["text"], "expanded original");
        assert_eq!(job.request()["attachments"], json!(["file"]));
    }
    #[test]
    fn id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        assert_eq!(
            job.request()["task_id"],
            format!("{}_{:06x}", "btw", job.work_id())
        );
    }
    #[test]
    fn ledger() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let v = units(&r);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["kind"], "side_agent");
        assert_eq!(v[0]["thread"], "s");
        drop(job);
        assert!(units(&r).is_empty());
    }
    #[test]
    fn newer() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        assert!(job.finish(&a, 4, "ok").unwrap().is_none());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn older() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        assert!(job.finish(&a, 2, "ok").unwrap().is_none());
    }
    #[test]
    fn cancel() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let mut j = job;
        j.cancel();
        j.cancel();
        assert_eq!(units(&r).len(), 1);
        assert!(j.finish(&a, 3, "ok").unwrap().is_none());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn answer() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let v = job.finish(&a, 3, "response").unwrap().unwrap();
        assert_eq!(v["session_id"], "s");
        assert_eq!(v["event_type"], "btw.complete");
        assert_eq!(v["payload"]["text"], "response");
        assert_eq!(v["payload"]["question"], "original");
        assert!(!v.to_string().contains("expanded"));
    }
    #[test]
    fn subject() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let mut other =
            AuthorityConnection::new("work", "here", &json!({"user_id":"other"}), false).unwrap();
        other.attach("s", 0, |_, _, _| true).unwrap();
        assert!(job.finish(&other, 3, "ok").is_err());
    }
    #[test]
    fn profile() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let mut other =
            AuthorityConnection::new("other", "here", &json!({"user_id":"owner"}), false).unwrap();
        other.attach("s", 0, |_, _, _| true).unwrap();
        assert!(job.finish(&other, 3, "ok").is_err());
    }
    #[test]
    fn closed() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let mut a = a;
        a.close();
        assert!(job.finish(&a, 3, "ok").is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn detached() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let mut a = a;
        a.detach("s");
        assert!(job.finish(&a, 3, "ok").is_err());
    }
    #[test]
    fn sibling() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let mut a = a;
        a.detach("other");
        assert!(job.finish(&a, 3, "ok").unwrap().is_some());
    }
    #[test]
    fn independent() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        let next = task(&a, &r, "prompt.btw", &p).unwrap();
        assert_ne!(job.work_id(), next.work_id());
        assert_eq!(units(&r).len(), 2);
        drop(next);
        assert_eq!(units(&r).len(), 1);
    }
    #[test]
    fn stop() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.btw", &p).unwrap();
        assert!(r.stop_authority_work().contains_key(&job.work_id()));
        drop(job);
        assert!(r.stop_authority_work().is_empty());
    }
}

mod question_policy {
    use super::*;
    #[test]
    fn deny() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        assert!(admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| Ok(("text".into(), vec![])),
            |profile, sid, v| {
                assert_eq!((profile, sid), ("work", "s"));
                assert_eq!(v["text"], "text");
                false
            }
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn prepare() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let err = admit(
            &a,
            &p,
            "prompt.btw",
            3,
            &r,
            |_, _, _| Err(AuthorityRefusal::new("bad_ref")),
            |_, _, _| panic!(),
        )
        .err()
        .unwrap();
        assert_eq!(err.reason, "bad_ref");
    }
    #[test]
    fn stopping() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        r.stop_authority_work();
        assert!(task(&a, &r, "prompt.btw", &p).is_err());
    }
    #[test]
    fn draining() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let mut a = a;
        a.draining = true;
        assert!(task(&a, &r, "prompt.btw", &p).is_err());
    }
    #[test]
    fn no_submit() {
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let mut reader = AuthorityConnection::new(
            "work",
            "here",
            &json!({"user_id":"owner","capabilities":["session:read"]}),
            false,
        )
        .unwrap();
        reader.attach("s", 0, |_, _, _| true).unwrap();
        assert!(task(&reader, &r, "prompt.btw", &p).is_err());
    }
}

mod background_refusals {
    use super::*;
    #[test]
    fn forbid_unknown() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","unknown":"x"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_role() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","role":"admin"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_user_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","user_id":"other"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_provider() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","provider":"p"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_api_key() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","api_key":"key"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_base_url() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","base_url":"site"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_model() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","model":"m"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_task_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","task_id":"id"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_parent() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","parent":"parent"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_profile_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile_id":"work"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_history() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","history":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","session":"s"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_cwd() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","cwd":"dir"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_context() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","context":"c"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_url() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","url":"local"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_question() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","question":"why"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_input_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","input_id":"i"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_submission_id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","submission_id":"j"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_queued() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","queued":false});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_tools() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","tools":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_generation() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","generation":2});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_capabilities() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","capabilities":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_files() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","files":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_attachment() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachment":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_runtime() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","runtime":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn forbid_token() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","token":"abc"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn empty() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":""});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn blank() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":" \t\n"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn null_text() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":null});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn array() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":[]});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn number() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":3});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn object() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn flag() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":true});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn wrong_profile() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile":"wrong"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn null_profile() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile":null});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn profile_number() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","profile":4});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn unknown_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"no","text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn empty_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"","text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn blank_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":" ","text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn null_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":null,"text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn list_session() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":[],"text":"hello"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn bad_media() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":"x"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn media_map() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":{}});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn media_flag() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":false});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn media_number() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"hello","attachments":4});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| panic!(),
            |_, _, _| panic!()
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
}

mod background_lifetime {
    use super::*;
    #[test]
    fn method() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        assert_eq!(job.request()["method"], "prompt.background");
    }
    #[test]
    fn expanded() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        assert_eq!(job.request()["text"], "expanded original");
        assert_eq!(job.request()["attachments"], json!(["file"]));
    }
    #[test]
    fn id() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        assert_eq!(
            job.request()["task_id"],
            format!("{}_{:06x}", "bg", job.work_id())
        );
    }
    #[test]
    fn ledger() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let v = units(&r);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["kind"], "side_agent");
        assert_eq!(v[0]["thread"], "s");
        drop(job);
        assert!(units(&r).is_empty());
    }
    #[test]
    fn newer() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        assert!(job.finish(&a, 4, "ok").unwrap().is_none());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn older() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        assert!(job.finish(&a, 2, "ok").unwrap().is_none());
    }
    #[test]
    fn cancel() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let mut j = job;
        j.cancel();
        j.cancel();
        assert_eq!(units(&r).len(), 1);
        assert!(j.finish(&a, 3, "ok").unwrap().is_none());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn answer() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let v = job.finish(&a, 3, "response").unwrap().unwrap();
        assert_eq!(v["session_id"], "s");
        assert_eq!(v["event_type"], "background.complete");
        assert_eq!(v["payload"]["text"], "response");
        assert!(v["payload"].get("question").is_none());
        assert!(!v.to_string().contains("expanded"));
    }
    #[test]
    fn subject() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let mut other =
            AuthorityConnection::new("work", "here", &json!({"user_id":"other"}), false).unwrap();
        other.attach("s", 0, |_, _, _| true).unwrap();
        assert!(job.finish(&other, 3, "ok").is_err());
    }
    #[test]
    fn profile() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let mut other =
            AuthorityConnection::new("other", "here", &json!({"user_id":"owner"}), false).unwrap();
        other.attach("s", 0, |_, _, _| true).unwrap();
        assert!(job.finish(&other, 3, "ok").is_err());
    }
    #[test]
    fn closed() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let mut a = a;
        a.close();
        assert!(job.finish(&a, 3, "ok").is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn detached() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let mut a = a;
        a.detach("s");
        assert!(job.finish(&a, 3, "ok").is_err());
    }
    #[test]
    fn sibling() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let mut a = a;
        a.detach("other");
        assert!(job.finish(&a, 3, "ok").unwrap().is_some());
    }
    #[test]
    fn independent() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        let next = task(&a, &r, "prompt.background", &p).unwrap();
        assert_ne!(job.work_id(), next.work_id());
        assert_eq!(units(&r).len(), 2);
        drop(next);
        assert_eq!(units(&r).len(), 1);
    }
    #[test]
    fn stop() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let job = task(&a, &r, "prompt.background", &p).unwrap();
        assert!(r.stop_authority_work().contains_key(&job.work_id()));
        drop(job);
        assert!(r.stop_authority_work().is_empty());
    }
}

mod background_policy {
    use super::*;
    #[test]
    fn deny() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        assert!(admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| Ok(("text".into(), vec![])),
            |profile, sid, v| {
                assert_eq!((profile, sid), ("work", "s"));
                assert_eq!(v["text"], "text");
                false
            }
        )
        .is_err());
        assert!(units(&r).is_empty());
    }
    #[test]
    fn prepare() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let err = admit(
            &a,
            &p,
            "prompt.background",
            3,
            &r,
            |_, _, _| Err(AuthorityRefusal::new("bad_ref")),
            |_, _, _| panic!(),
        )
        .err()
        .unwrap();
        assert_eq!(err.reason, "bad_ref");
    }
    #[test]
    fn stopping() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        r.stop_authority_work();
        assert!(task(&a, &r, "prompt.background", &p).is_err());
    }
    #[test]
    fn draining() {
        let a = actor();
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let mut a = a;
        a.draining = true;
        assert!(task(&a, &r, "prompt.background", &p).is_err());
    }
    #[test]
    fn no_submit() {
        let r = RuntimeWorkers::default();
        let p = json!({"session_id":"s","text":"original"});
        let mut reader = AuthorityConnection::new(
            "work",
            "here",
            &json!({"user_id":"owner","capabilities":["session:read"]}),
            false,
        )
        .unwrap();
        reader.attach("s", 0, |_, _, _| true).unwrap();
        assert!(task(&reader, &r, "prompt.background", &p).is_err());
    }
}

mod shape {
    use super::*;
    #[test]
    fn array() {
        assert!(parse_side_attachments(&json!([])).is_err());
    }
    #[test]
    fn flag() {
        assert!(parse_side_attachments(&json!(true)).is_err());
    }
    #[test]
    fn number() {
        assert!(parse_side_attachments(&json!(3)).is_err());
    }
    #[test]
    fn string() {
        assert!(parse_side_attachments(&json!("p")).is_err());
    }
    #[test]
    fn object() {
        assert!(parse_side_attachments(&json!({})).is_err());
    }
    #[test]
    fn missing() {
        assert!(parse_side_attachments(&json!([{}])).is_err());
    }
    #[test]
    fn path() {
        assert!(parse_side_attachments(&json!([{"path":"p"}])).is_err());
    }
    #[test]
    fn mime() {
        assert!(parse_side_attachments(&json!([{"mime":"image/png"}])).is_err());
    }
    #[test]
    fn blank() {
        assert!(parse_side_attachments(&json!([{"path":"","mime":"image/png"}])).is_err());
    }
    #[test]
    fn unknown() {
        assert!(parse_side_attachments(&json!([{"path":"p","mime":"image/bmp"}])).is_err());
    }
    #[test]
    fn pdf() {
        assert!(parse_side_attachments(&json!([{"path":"p","mime":"application/pdf"}])).is_err());
    }
    #[test]
    fn svg() {
        assert!(parse_side_attachments(&json!([{"path":"p","mime":"image/svg+xml"}])).is_err());
    }
    #[test]
    fn case() {
        assert!(parse_side_attachments(&json!([{"path":"p","mime":"Image/png"}])).is_err());
    }
    #[test]
    fn extra() {
        assert!(
            parse_side_attachments(&json!([{"path":"p","mime":"audio/mp3","size":4}])).is_err()
        );
    }
    #[test]
    fn invalid_path() {
        assert!(parse_side_attachments(&json!([{"path":4,"mime":"image/png"}])).is_err());
    }
    #[test]
    fn invalid_type() {
        assert!(parse_side_attachments(&json!([{"path":"p","mime":4}])).is_err());
    }
    #[test]
    fn partial() {
        assert!(parse_side_attachments(&json!([{"path":"p","mime":"image/png"},null])).is_err());
    }
    #[test]
    fn directory() {
        assert!(parse_side_attachments(&json!([["p", "image/png"]])).is_err());
    }
}

mod shapes {
    use super::*;
    #[test]
    fn null() {
        assert_eq!(parse_side_attachments(&Value::Null).unwrap(), None);
    }
    #[test]
    fn limit() {
        let v = vec![json!({"path":"p","mime":"image/jpeg"}); 10];
        assert_eq!(
            parse_side_attachments(&json!(v)).unwrap().unwrap().len(),
            10
        );
    }
    #[test]
    fn excess() {
        let v = vec![json!({"path":"p","mime":"image/jpeg"}); 11];
        assert!(parse_side_attachments(&json!(v)).is_err());
    }
    #[test]
    fn order() {
        let v = json!([{"path":"b","mime":"video/mp4"},{"path":"a","mime":"audio/wav"},{"path":"b","mime":"video/mp4"}]);
        let r = parse_side_attachments(&v).unwrap().unwrap();
        assert_eq!(
            r.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(),
            ["b", "a", "b"]
        );
    }
}

mod local {
    use super::*;
    #[test]
    fn regular() {
        let t = Temp::new();
        let p = t.0.join("sample");
        let raw = p.to_str().unwrap().to_owned();
        let items = vec![(raw.clone(), "image/png".to_owned())];
        fs::write(&p, b"data").unwrap();
        assert_eq!(
            check_session_files(&items, std::slice::from_ref(&raw)).unwrap(),
            [raw]
        );
    }
    #[test]
    fn gone() {
        let t = Temp::new();
        let p = t.0.join("sample");
        let raw = p.to_str().unwrap().to_owned();
        let items = vec![(raw.clone(), "image/png".to_owned())];
        assert!(check_session_files(&items, &[raw])
            .unwrap_err()
            .contains("no longer exists"));
    }
    #[test]
    fn dir() {
        let t = Temp::new();
        let p = t.0.join("sample");
        let raw = p.to_str().unwrap().to_owned();
        let items = vec![(raw.clone(), "image/png".to_owned())];
        fs::create_dir(&p).unwrap();
        assert!(check_session_files(&items, &[raw]).is_err());
    }
    #[test]
    fn foreign() {
        let t = Temp::new();
        let p = t.0.join("sample");
        let raw = p.to_str().unwrap().to_owned();
        let items = vec![(raw.clone(), "image/png".to_owned())];
        fs::write(&p, b"data").unwrap();
        assert!(check_session_files(&items, &[])
            .unwrap_err()
            .contains("not staged"));
    }
    #[test]
    fn redacted() {
        let t = Temp::new();
        let p = t.0.join("sample");
        let raw = p.to_str().unwrap().to_owned();
        let items = vec![(raw.clone(), "image/png".to_owned())];
        let err = check_session_files(&items, &[]).unwrap_err();
        assert!(err.contains("sample"));
        assert!(!err.contains(t.0.to_str().unwrap()));
    }
}

mod limits {
    use super::*;
    #[test]
    fn capacity() {
        let t = Temp::new();
        let runtime = RuntimeWorkers::default();
        assert!(SideQueue::new(runtime, 0, Deny, &t.0, 1, 0).is_err());
    }
    #[test]
    fn bytes() {
        let t = Temp::new();
        let runtime = RuntimeWorkers::default();
        assert!(SideQueue::new(runtime, 0, Deny, &t.0, 0, 1).is_err());
    }
    #[test]
    fn file() {
        let t = Temp::new();
        let runtime = RuntimeWorkers::default();
        let f = t.0.join("file");
        fs::write(&f, b"x").unwrap();
        assert!(SideQueue::new(runtime, 0, Deny, &f, 1, 1).is_err());
    }
    #[test]
    fn generation() {
        let t = Temp::new();
        let runtime = RuntimeWorkers::default();
        let mut q = SideQueue::new(runtime, 4, Deny, &t.0, 1, 1).unwrap();
        assert!(q.advance(3).is_err());
        assert_eq!(q.generation(), 4);
        assert!(!q.cancel("unknown"));
        assert_eq!(q.outstanding(), 0);
    }
}
