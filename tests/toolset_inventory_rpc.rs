#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_tools.rs"]
pub mod support;
use support::*;
fn names(items: &[&str]) -> Names {
    items.iter().map(|s| s.to_string()).collect()
}
use amateras_agent::tui_gateway::{
    command_discovery::Catalog, method_ctx::WithDiscovery, methods_tools::Discovery,
};
use client::{
    actor, link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Handler, Host,
    Transport,
};
use fixture::{json, root, Value};
use std::{cell::Cell, sync::atomic::Ordering};
const LIST: &str = "tools.list";
const SUMMARY: &str = "toolsets.list";
const SHOW: &str = "tools.show";
const COMPLETE: &str = "complete.slash";
fn commands() -> Catalog {
    let mut c = Catalog::default();
    assert!(c.add(
        "tools",
        "manage",
        "CLI",
        &["manage"],
        &["enable", "disable", "list"]
    ));
    assert!(c.add("other", "ordinary command", "CLI", &[], &["unrelated"]));
    c
}
fn visible() -> Names {
    names(&[
        "first",
        "runtime",
        "ask_user",
        "mcp__docs__find",
        "extension",
        "not_yours",
        "catalog_entry",
        "project_view",
    ])
}
fn attached() -> Transport {
    let mut t = link();
    let r = rpc(&mut t, &mut Host::default(), "session.resume", params());
    assert!(r.get("result").is_some(), "{r}");
    t
}
struct OwnerGuard {
    checks: Cell<usize>,
    revoke: usize,
}
impl Handler for OwnerGuard {
    fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
        sid == root() && a.subject() == "owner"
    }
    fn owner(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.checks.set(self.checks.get() + 1);
        if !self.owns(a, sid) || self.checks.get() >= self.revoke {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
        true
    }
    fn call(&mut self, _: &AuthorityConnection, m: &str, _: &Value) -> ControlResult {
        panic!("legacy fallback for {m}")
    }
}
fn checked(r: &Value) -> &Value {
    assert!(r.get("result").is_some(), "{r}");
    for hidden in [
        "PRIVATE",
        "Private.",
        "zulu",
        "not_yours",
        "needs_key",
        "credential",
        "other session",
        "tool_search",
        "catalog_entry",
        "project_view",
        "missing_dep",
    ] {
        assert!(!r.to_string().contains(hidden), "{hidden} {r}")
    }
    &r["result"]
}
fn menu(v: &Value) -> Names {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["text"].as_str().unwrap().to_string())
        .collect()
}
fn run(mode: &str, method: &str) {
    let mut p = Prepared::new();
    let catalog = commands();
    let mut owner = OwnerGuard {
        checks: Cell::new(0),
        revoke: usize::MAX,
    };
    let mut t = if matches!(mode, "unattached" | "unattached_implicit") {
        link()
    } else {
        attached()
    };
    let mut body = if matches!(
        mode,
        "implicit" | "unattached_implicit" | "implicit_revoked" | "implicit_stale"
    ) {
        json!({})
    } else {
        params()
    };
    if method == COMPLETE {
        body["text"] = json!("/tools disable ")
    }
    let mut allow = visible();
    match mode {
        "empty" => allow.clear(),
        "detached" => {
            let r = rpc(
                &mut t,
                &mut owner,
                "session.detach",
                json!({"session_id":root(),"subscription_id":"sub"}),
            );
            assert_eq!(r["result"]["detached"], true)
        }
        "bad_session" => body["session_id"] = json!("other"),
        "null" => body["session_id"] = Value::Null,
        "malformed" => body["session_id"] = json!(false),
        "extra" => body["visible"] = json!(["*"]),
        "deny" => owner.revoke = 1,
        "revoked" | "implicit_revoked" => owner.revoke = 2,
        "expired" => p.registry.invalidate_check_fn_cache(),
        "replaced" => p.registry = registry(),
        "removed" => p.registry.clear_session("route"),
        "new_alias" => p
            .registry
            .register_toolset_alias("docs", "mcp-docs")
            .unwrap(),
        "generation" => p.scope.generation += 1,
        "wrong_context" => p.ctx.session_id = "other".into(),
        "wrong_route" => p.ctx.session_key = "other".into(),
        "wrong_platform" => p.ctx.platform = "desktop".into(),
        "changed_both" => {
            p.ctx.session_key = "other".into();
            p.scope.registry_key = "other".into()
        }
        "closed" => t.close(),
        "single" => allow = names(&["first"]),
        "disabled_only" => allow = names(&["ask_user"]),
        _ => (),
    }
    let checks = Cell::new(0);
    let current = |s: &ToolScope| {
        checks.set(checks.get() + 1);
        s.generation == 3
            && !matches!(mode, "stale" | "implicit_stale")
            && (mode != "late" || checks.get() == 1)
    };
    // The initial profile selection deliberately disagrees with the session.
    let old = names(&["clarify"]);
    let id = root();
    let discovery = Discovery::new(
        "owner",
        "work",
        Some(&id),
        &catalog,
        &p.registry,
        &allow,
        &old,
    )
    .with_session_tools(p.view(&current))
    .unwrap();
    let mut h = WithDiscovery::new(&mut owner, discovery);
    let r = rpc(&mut t, &mut h, method, body.clone());
    if matches!(
        mode,
        "normal" | "implicit" | "empty" | "single" | "disabled_only" | "twice"
    ) {
        let v = checked(&r);

        match method {
            LIST | SUMMARY => {
                let rows = v["toolsets"].as_array().unwrap();
                let labels: Vec<_> = rows.iter().map(|x| x["name"].as_str().unwrap()).collect();
                let expected: Vec<_> = match mode {
                    "empty" => vec![],
                    "single" => vec!["alias"],
                    "disabled_only" => vec!["clarify"],
                    _ => vec!["alias", "clarify", "extras", "mcp-docs", "second"],
                };
                assert_eq!(labels, expected, "{v}");
                for row in rows {
                    assert_eq!(row["tool_count"], 1);
                    assert_eq!(row["enabled"], row["name"] != "clarify");
                    assert_eq!(row.get("tools").is_some(), method == LIST);
                    if method == LIST {
                        let name = match row["name"].as_str().unwrap() {
                            "alias" => "first",
                            "clarify" => "ask_user",
                            "extras" => "extension",
                            "mcp-docs" => "mcp__docs__find",
                            "second" => "runtime",
                            _ => unreachable!(),
                        };
                        assert_eq!(row["tools"], json!([name]));
                    }
                }
            }
            SHOW => {
                let count = match mode {
                    "empty" | "disabled_only" => 0,
                    "single" => 1,
                    _ => 4,
                };
                assert_eq!(v["total"], count);
                assert!(!v.to_string().contains("ask_user"));
                if count == 4 {
                    assert!(v.to_string().contains("Published."))
                }
            }
            COMPLETE => {
                let expected = match mode {
                    "single" => names(&["alpha"]),
                    "disabled_only" | "empty" => Names::new(),
                    _ => names(&["alpha", "extras", "second", "docs:"]),
                };
                assert_eq!(menu(v), expected, "{v}");
            }
            _ => unreachable!(),
        }
        assert_eq!(checks.get(), 2);
        if mode == "twice" {
            assert_eq!(rpc(&mut t, &mut h, method, body), r);
            assert_eq!(checks.get(), 4)
        }
    } else {
        assert!(
            r.get("error").is_some() && r.get("result").is_none(),
            "{mode} {method} {r}"
        );
        if matches!(
            mode,
            "expired"
                | "generation"
                | "late"
                | "implicit_stale"
                | "stale"
                | "changed_both"
                | "removed"
                | "replaced"
                | "new_alias"
        ) {
            assert_eq!(r["error"]["message"], "stale_generation", "{r}")
        }
    }
    assert_eq!(p.probes.load(Ordering::Relaxed), 2)
}
macro_rules! verify{
    ($($case:ident),*)=>{$(mod $case{
        #[test]fn detailed(){super::run(stringify!($case),super::LIST)}
        #[test]fn summary(){super::run(stringify!($case),super::SUMMARY)}
        #[test]fn show(){super::run(stringify!($case),super::SHOW)}
        #[test]fn complete(){super::run(stringify!($case),super::COMPLETE)}
    })*}
}
verify!(
    normal,
    implicit,
    empty,
    single,
    disabled_only,
    twice,
    unattached,
    unattached_implicit,
    detached,
    bad_session,
    null,
    malformed,
    extra,
    deny,
    revoked,
    implicit_revoked,
    expired,
    replaced,
    removed,
    new_alias,
    generation,
    wrong_context,
    wrong_route,
    wrong_platform,
    changed_both,
    closed,
    stale,
    implicit_stale,
    late
);

#[test]
fn readonly_access_and_unrelated_completion() {
    let p = Prepared::new();
    let c = commands();
    let allow = visible();
    let id = root();
    let current = Cell::new(true);
    let valid = |_: &ToolScope| current.get();
    let mut h = Discovery::new("owner", "work", Some(&id), &c, &p.registry, &allow, &allow)
        .with_session_tools(p.view(&valid))
        .unwrap();
    let reader = actor(&["read"]);
    for method in [LIST, SUMMARY, SHOW] {
        assert!(h.toolset_list(&reader, method, &params()).unwrap().is_ok());
        assert!(h
            .toolset_list(&actor(&["control"]), method, &params())
            .unwrap()
            .is_err());
    }
    current.set(false);
    let v = h
        .call(&reader, COMPLETE, &json!({"text":"/other u"}))
        .unwrap();
    assert!(menu(&v).contains("unrelated"));
    assert!(h
        .call(&reader, COMPLETE, &json!({"text":"/tools enable "}))
        .is_err());
}
#[test]
fn enable_disable_alias_and_multiple_arguments() {
    let p = Prepared::new();
    let c = commands();
    let allow = visible();
    let id = root();
    let mut h = Discovery::new("owner", "work", Some(&id), &c, &p.registry, &allow, &allow)
        .with_session_tools(p.view(&|_| true))
        .unwrap();
    let mut t = attached();
    for (text, expected) in [
        ("/tools enable ", vec!["clarify", "docs:"]),
        ("/manage enable cl", vec!["clarify"]),
        ("/tools disable alpha ", vec!["second", "extras", "docs:"]),
        ("/tools enable clarify docs: ", vec![]),
        ("/tools disable d", vec!["docs:"]),
    ] {
        let r = rpc(
            &mut t,
            &mut h,
            COMPLETE,
            json!({"text":text,"session_id":root()}),
        );
        assert_eq!(menu(checked(&r)), names(&expected), "{text} {r}");
    }
}
#[test]
fn scope_and_registry_are_checked_when_binding() {
    let p = Prepared::new();
    let r = registry();
    let c = commands();
    let allow = visible();
    let id = root();
    for (subject, profile, session, registry) in [
        ("other", "work", Some(id.as_str()), &p.registry),
        ("owner", "other", Some(id.as_str()), &p.registry),
        ("owner", "work", None, &p.registry),
        ("owner", "work", Some("other"), &p.registry),
        ("owner", "work", Some(id.as_str()), &r),
    ] {
        assert!(
            Discovery::new(subject, profile, session, &c, registry, &allow, &allow)
                .with_session_tools(p.view(&|_| true))
                .is_err()
        )
    }
}
