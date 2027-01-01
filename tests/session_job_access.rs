#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/jobs.rs"]
pub mod jobs;
#[path = "transfer/reset.rs"]
pub mod reset;
use client::*;
use fixture::*;
use jobs::*;
fn check(method: &str, case: &str, local: bool) {
    let read = matches!(method, "process.list" | "subagent.list" | "subagent.tail");
    let mut w = Work::new(
        0,
        vec![row("proc_1234", &root(), &reset::route(), false)],
        "",
    );
    w.local = local;
    w.owner.records.push(child("nested", &root()));
    let mut a = actor(if case == "read_only" {
        &["read"]
    } else {
        &["read", "control"]
    });
    let mut p = json!({"session_id":root(),"profile":"work"});
    if method == "process.kill" {
        p["process_id"] = json!("proc_1234")
    }
    if matches!(
        method,
        "subagent.interrupt" | "subagent.steer" | "subagent.tail"
    ) {
        p["subagent_id"] = json!("nested")
    }
    if method == "subagent.steer" {
        p["text"] = json!("hello")
    }
    if case == "legacy" || case == "unsubscribed" {
        let mut t = link();
        let mut h = Host::default();
        if case == "legacy" {
            rpc(
                &mut t,
                &mut h,
                "session.resume",
                json!({"session_id":root()}),
            );
            let r = rpc(&mut t, &mut h, method, p);
            assert_eq!(r["error"]["message"], "unknown_method", "{r}")
        } else {
            let r = rpc(&mut t, &mut w.scope(), method, p);
            assert_eq!(r["error"]["message"], "permission_denied", "{r}")
        }
        assert!(w.owner.events.is_empty() && w.log.borrow().is_empty());
        return;
    }
    if case == "stale" {
        w.owner.target = "other".into()
    }
    if case == "storage" {
        w.db.execute("DELETE FROM state_meta", []).unwrap();
    }
    if case == "missing_store" {
        w.db.execute("DROP TABLE messages", []).unwrap();
        w.db.execute("DROP TABLE sessions", []).unwrap();
    }
    if case == "principal" || case == "receipt_route" {
        let mut v = reset::saved(&w.db);
        v[if case == "principal" {
            "principal_id"
        } else {
            "route"
        }] = json!("other");
        reset::save(&w.db, &v);
    }
    let mut s = w.scope();
    let expected = match case {
        "read_only" if !read => "permission_denied",
        "draining" => {
            a.draining = true;
            if read {
                ""
            } else {
                "runtime_draining"
            }
        }
        "closed" => {
            a.close();
            "runtime_retired"
        }
        "detached" => {
            a.detach(&root());
            "permission_denied"
        }
        "profile" => {
            p["profile"] = json!("foreign");
            "profile_mismatch"
        }
        "owner" => {
            s.subject = "foreign";
            "permission_denied"
        }
        "home" => {
            s.profile = "foreign";
            "permission_denied"
        }
        "session" => {
            s.session = "foreign";
            "permission_denied"
        }
        "extra" => {
            p["route"] = json!("bypass");
            "invalid_params"
        }
        "empty" => {
            p["session_id"] = json!(" ");
            "invalid_params"
        }
        "managed" => {
            s.managed = true;
            "unsupported_projection"
        }
        "no_store" => {
            s.store_key = "";
            "permission_denied"
        }
        "stale" => "stale_generation",
        "storage" if local => "storage_unavailable",
        "missing_store" if method.starts_with("process.") || method == "subagent.list" => {
            "storage_unavailable"
        }
        "principal" | "receipt_route" if local => "permission_denied",
        _ => "",
    };
    let r = s.dispatch(&a, method, &p);
    if expected.is_empty() {
        assert!(r.is_ok(), "{case} {local} {r:?}")
    } else {
        assert_eq!(r.unwrap_err().reason, expected, "{case} {local}");
        assert!(w.owner.events.is_empty() && w.log.borrow().is_empty())
    }
}
macro_rules! cases{
 ($method:literal,$($name:ident),*)=>{$(
    mod $name{
        #[test]fn messaging(){crate::check($method,stringify!($name),false)}
        #[test]fn local(){crate::check($method,stringify!($name),true)}
    }
 )*}
}
macro_rules! methods{
 ($($name:ident => $method:literal),*)=>{$(
 mod $name{
    cases!($method,legacy,unsubscribed,read_only,draining,closed,detached,profile,owner,home,session,extra,empty,managed,no_store,stale,storage,principal,receipt_route,missing_store,valid);
 }
 )*}
}
methods!(list=>"process.list",kill=>"process.kill",stop=>"process.stop",roster=>"subagent.list",tail=>"subagent.tail",steer=>"subagent.steer",interrupt=>"subagent.interrupt");

#[test]
fn evicted_parent_allows_only_durable_roster_and_direct_processes() {
    let mut w = Work::new(
        2,
        vec![
            row("proc_1234", &root(), &reset::route(), false),
            row("proc_abcd", "nested", &reset::route(), false),
        ],
        "",
    );
    w.owner.records.push(child("nested", &w.owner.target));
    w.owner.records.push(child("older", &root()));
    let a = actor(&["read", "control"]);
    let mut s = w.scope();
    s.agent_session = None;
    let p = json!({"session_id":root()});
    let list = s.dispatch(&a, "subagent.list", &p).unwrap();
    assert_eq!(list["subagents"].as_array().unwrap().len(), 2);
    let ps = s.dispatch(&a, "process.list", &p).unwrap();
    assert_eq!(ps["processes"].as_array().unwrap().len(), 1);
    assert_eq!(ps["processes"][0]["session_id"], "proc_1234");
    for id in ["nested", "older"] {
        let mut q = json!({"session_id":root(),"subagent_id":id});
        assert_eq!(
            s.dispatch(&a, "subagent.tail", &q).unwrap()["available"],
            false
        );
        assert_eq!(
            s.dispatch(&a, "subagent.interrupt", &q).unwrap()["found"],
            false
        );
        q["text"] = json!("hello");
        assert_eq!(
            s.dispatch(&a, "subagent.steer", &q).unwrap()["status"],
            "rejected"
        );
    }
    assert!(w.owner.events.is_empty());
}

#[test]
fn reject_malformed_job_selectors_before_owner_access() {
    let mut w = Work::new(0, vec![], "");
    let a = actor(&["read", "control"]);
    let mut s = w.scope();
    for value in [
        Value::Null,
        json!(false),
        json!({}),
        json!(""),
        json!("  "),
        json!(42),
    ] {
        for method in [
            "process.kill",
            "subagent.interrupt",
            "subagent.tail",
            "subagent.steer",
        ] {
            let mut p = json!({"session_id":root()});
            if method == "process.kill" {
                p["process_id"] = value.clone()
            } else {
                p["subagent_id"] = value.clone()
            }
            if method == "subagent.steer" {
                p["text"] = json!("message");
                assert_eq!(
                    s.dispatch(&a, method, &p).unwrap_err().reason,
                    "invalid_params"
                );
                p["subagent_id"] = json!("mine");
                p["text"] = value.clone();
            }
            assert_eq!(
                s.dispatch(&a, method, &p).unwrap_err().reason,
                "invalid_params"
            );
        }
    }
    assert!(w.owner.events.is_empty());
}
