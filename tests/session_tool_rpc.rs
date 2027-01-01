#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_tools.rs"]
pub mod support;
use client::{
    actor, link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Handler, Host,
    Transport,
};
use fixture::{json, root, Value};
use support::*;

use amateras_agent::{
    hermes_cli::{
        gateway_agent::Authorized,
        gateway_cli_commands::{Connection, GatewayClientError},
        gateway_tools::GatewayProcessView,
    },
    tui_gateway::{
        command_discovery::Catalog,
        method_ctx::{WithDiscovery, WithSessionTools},
        methods_tools::Discovery,
    },
};
use std::{cell::Cell, sync::atomic::Ordering};
const SHOW: &str = "tools.show";
struct Guard {
    count: Cell<usize>,
    revoke_at: usize,
}
impl Handler for Guard {
    fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
        a.subject() == "owner" && sid == root()
    }
    fn owner(&self, a: &AuthorityConnection, sid: &str) -> ControlResult<()> {
        self.count.set(self.count.get() + 1);
        if self.count.get() >= self.revoke_at || !self.owns(a, sid) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
        true
    }
    fn call(&mut self, _: &AuthorityConnection, m: &str, _: &Value) -> ControlResult {
        panic!("unexpected legacy dispatch {m}")
    }
}
fn attached() -> Transport {
    let mut t = link();
    let r = rpc(&mut t, &mut Host::default(), "session.resume", params());
    assert!(r.get("result").is_some(), "{r}");
    t
}
fn expected() -> Value {
    json!({"total":6,"sections":[
        {"name":"alpha","tools":[{"name":"first","description":"v1.2."},{"name":"zulu","description":"Last."}]},
        {"name":"extras","tools":[{"name":"extension","description":"From a plugin"}]},
        {"name":"mcp-docs","tools":[{"name":"mcp__docs__find","description":"From MCP"}]},
        {"name":"second","tools":[{"name":"beta","description":"日本語の説明"},{"name":"runtime","description":"Published."}]}
    ]})
}
fn scenario(case: &str, order: &str) {
    let mut prepared = Prepared::new();
    let mut base = Guard {
        count: Cell::new(0),
        revoke_at: usize::MAX,
    };
    let mut t = if case == "unattached" {
        link()
    } else {
        attached()
    };
    let mut p = params();
    match case {
        "success" | "stale" | "late" | "unattached" | "twice" => (),
        "denied" => base.revoke_at = 1,
        "revoked" => base.revoke_at = 2,
        "draining" => t.draining(true),
        "closed" => t.close(),
        "detached" => {
            let r = rpc(
                &mut t,
                &mut base,
                "session.detach",
                json!({"session_id":root(),"subscription_id":"sub"}),
            );
            assert_eq!(r["result"]["detached"], true, "{r}")
        }
        "foreign" => p["session_id"] = json!("other"),
        "null" => p["session_id"] = Value::Null,
        "invalid" => p["session_id"] = json!(2),
        "blank" => p["session_id"] = json!(""),
        "extra" => p["enabled"] = json!(["all"]),
        "request_generation" => p["generation"] = json!(3),
        "profile" => prepared.scope.profile = "other".into(),
        "subject" => prepared.scope.subject = "other".into(),
        "registry_key" => prepared.scope.registry_key = "other".into(),
        "scope_platform" => prepared.scope.platform = "desktop".into(),
        "context_session" => prepared.ctx.session_id = "another".into(),
        "context_platform" => prepared.ctx.platform = "tui".into(),
        "registry_platform" => {
            prepared.ctx.platform = "tui".into();
            prepared.scope.platform = "tui".into()
        }
        "registry_session" => {
            prepared.ctx.session_key = "other".into();
            prepared.scope.registry_key = "other".into()
        }
        "registry_replaced" => prepared.registry = registry(),
        "cache_invalidated" => prepared.registry.invalidate_check_fn_cache(),
        "removed" => {
            prepared.registry.deregister(Some("route"), "first");
        }
        "added" => prepared
            .registry
            .register(Some("route"), entry("new_tool", "alpha", "new"), false)
            .unwrap(),
        "generation" => prepared.scope.generation += 1,
        "empty_key" => {
            prepared.scope.registry_key.clear();
            prepared.ctx.session_key.clear()
        }
        _ => unreachable!(),
    }
    let checks = Cell::new(0);
    let current = |s: &ToolScope| {
        checks.set(checks.get() + 1);
        case != "stale" && (case != "late" || checks.get() == 1) && s.generation == 3
    };
    let catalog = Catalog::default();
    let names = Names::from(["not_yours".into(), "alpha".into()]);
    let registry = ToolRegistry::default();
    let id = root();
    let discovery = Discovery::new(
        "owner",
        "work",
        Some(&id),
        &catalog,
        &registry,
        &names,
        &names,
    );
    let send = |h: &mut dyn FnMut(Value) -> Value| {
        let r = h(p.clone());
        if matches!(case, "success" | "draining" | "twice") {
            assert_eq!(r["result"], expected(), "{case} {r}");
            if case == "twice" {
                assert_eq!(h(p.clone())["result"], expected())
            }
        } else {
            assert!(
                r.get("error").is_some() && r.get("result").is_none(),
                "{case} {r}"
            );
            assert!(!r.to_string().contains("Published"));
            if matches!(
                case,
                "late"
                    | "stale"
                    | "generation"
                    | "cache_invalidated"
                    | "registry_replaced"
                    | "removed"
                    | "added"
                    | "registry_session"
                    | "registry_platform"
            ) {
                assert_eq!(r["error"]["message"], "stale_generation", "{r}")
            }
        }
    };
    match order {
        "inner" => {
            let mut tools = WithSessionTools {
                host: &mut base,
                tools: prepared.view(&current),
            };
            let mut h = WithDiscovery::new(&mut tools, discovery);
            send(&mut |v| rpc(&mut t, &mut h, SHOW, v));
        }
        "outer" => {
            let mut discovery = WithDiscovery::new(&mut base, discovery);
            let mut h = WithSessionTools {
                host: &mut discovery,
                tools: prepared.view(&current),
            };
            send(&mut |v| rpc(&mut t, &mut h, SHOW, v));
        }
        _ => {
            let mut h = WithSessionTools {
                host: &mut base,
                tools: prepared.view(&current),
            };
            send(&mut |v| rpc(&mut t, &mut h, SHOW, v));
        }
    }
    assert_eq!(prepared.probes.load(Ordering::Relaxed), 2);
    if case == "twice" {
        assert_eq!(checks.get(), 4)
    }
    if case == "revoked" {
        assert_eq!(base.count.get(), 2)
    }
}
macro_rules! scenario_set{
    ($($case:ident),*)=>{$(mod $case{
        #[test]fn plain(){super::scenario(stringify!($case),"plain")}
        #[test]fn inside_discovery(){super::scenario(stringify!($case),"inner")}
        #[test]fn outside_discovery(){super::scenario(stringify!($case),"outer")}
    })*}
}
scenario_set!(
    success,
    twice,
    stale,
    late,
    unattached,
    denied,
    revoked,
    draining,
    closed,
    detached,
    foreign,
    null,
    invalid,
    blank,
    extra,
    request_generation,
    profile,
    subject,
    registry_key,
    scope_platform,
    context_session,
    context_platform,
    registry_platform,
    registry_session,
    registry_replaced,
    cache_invalidated,
    removed,
    added,
    generation,
    empty_key
);
#[test]
fn legacy_handler_never_receives_session_tools() {
    let mut h = Guard {
        count: Cell::new(0),
        revoke_at: usize::MAX,
    };
    let r = rpc(&mut attached(), &mut h, SHOW, params());
    assert_eq!(r["error"]["message"], "unknown_method", "{r}");
}
#[test]
fn read_only_actor_needs_no_control_or_submit() {
    let p = Prepared::new();
    let mut a = actor(&["read"]);
    let tools = p.view(&|_| true);
    let mut v = params();
    v["profile"] = json!("work");
    assert_eq!(tools.show(&a, &v, || Ok(())).unwrap(), expected());
    a.detach(&root());
    assert!(tools.show(&a, &v, || panic!("detached")).is_err());
    assert!(tools
        .show(&actor(&["control"]), &v, || panic!("no read"))
        .is_err());
}
#[test]
fn static_discovery_requires_subscription_for_explicit_session() {
    let catalog = Catalog::default();
    let visible = Names::from(["first".into()]);
    let enabled = Names::from(["alpha".into()]);
    let id = root();
    let mut r = ToolRegistry::default();
    r.register(Some(&id), entry("first", "alpha", "One. More"), false)
        .unwrap();
    let mut h = Discovery::new("owner", "work", Some(&id), &catalog, &r, &visible, &enabled);
    assert!(rpc(&mut link(), &mut h, SHOW, params())["error"].is_object());
    let mut t = attached();
    let legacy = rpc(&mut t, &mut h, SHOW, json!({}));
    assert_eq!(legacy["result"]["total"], 1);
    assert_eq!(rpc(&mut t, &mut h, SHOW, params()), legacy);
}

struct Remote {
    t: Transport,
    source: Prepared,
    mode: &'static str,
    calls: u64,
}
impl Connection for Remote {
    fn call(&mut self, m: &str, p: Value) -> Result<Value, GatewayClientError> {
        assert_eq!(m, SHOW);
        assert_eq!(p, params());
        self.calls += 1;
        if self.mode == "error" {
            return Err(GatewayClientError {
                message: "offline".into(),
                detail: None,
            });
        }
        let mut h = WithSessionTools {
            host: &mut Host::default(),
            tools: self.source.view(&|_| true),
        };
        let mut r = rpc(&mut self.t, &mut h, m, p)["result"].take();
        match self.mode {
            "too_many" => r["total"] = json!(7),
            "negative" => r["total"] = json!(-1),
            "missing_total" => {
                r.as_object_mut().unwrap().remove("total");
            }
            "duplicate" => r["sections"][1]["tools"][0]["name"] = json!("first"),
            "blank_group" => r["sections"][1]["name"] = json!("  "),
            "blank_tool" => r["sections"][0]["tools"][0]["name"] = json!(""),
            "bad_desc" => r["sections"][0]["tools"][0]["description"] = Value::Null,
            "wrong_shape" => r["sections"] = json!({}),
            "no_rows" => r = json!({"sections":[],"total":0}),
            _ => (),
        }
        Ok(r)
    }
}
impl Authorized for Remote {
    fn permits(&self, m: &str, p: &Value) -> bool {
        self.mode != "deny" && m == SHOW && p == &params()
    }
    fn epoch(&self) -> u64 {
        if self.mode == "replace" {
            self.calls
        } else {
            3
        }
    }
}
fn cli_case(mode: &'static str) {
    let mut c = Remote {
        t: attached(),
        source: Prepared::new(),
        mode,
        calls: 0,
    };
    let v = GatewayProcessView::bind(if mode == "empty_session" {
        " "
    } else {
        &c.source.scope.session
    });
    let result = v.session_tools(&mut c);
    match mode {
        "ok" => {
            let (tools, groups) = result.unwrap();
            assert_eq!(groups.len(), 6);
            assert_eq!(groups["mcp__docs__find"], "mcp-docs");
            assert_eq!(groups["extension"], "extras");
            assert_eq!(
                tools[0],
                json!({"type":"function","function":{"name":"first","description":"v1.2."}})
            );
            assert_eq!(tools[5]["function"]["description"], "Published.");
        }
        "no_rows" => assert_eq!(result.unwrap(), Default::default()),
        "error" => assert_eq!(result.unwrap_err(), "offline"),
        "replace" => assert_eq!(result.unwrap_err(), "gateway connection replaced"),
        _ => assert!(result.is_err(), "{mode}"),
    }
    assert_eq!(
        c.calls,
        u64::from(!matches!(mode, "deny" | "empty_session"))
    );
}
macro_rules! clients{
    ($($name:ident),*)=>{mod cli{$(#[test]fn $name(){super::cli_case(stringify!($name))})*}}
}
clients!(
    ok,
    no_rows,
    deny,
    replace,
    error,
    empty_session,
    too_many,
    negative,
    missing_total,
    duplicate,
    blank_group,
    blank_tool,
    bad_desc,
    wrong_shape
);
