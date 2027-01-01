#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/skill_tree.rs"]
pub mod tree;
use amateras_agent::{
    hermes_cli::{
        gateway_agent::Authorized,
        gateway_cli_commands::{Connection, GatewayClientError},
        gateway_plugin_commands::Catalog as ClientCache,
        gateway_tools::GatewayProcessView,
    },
    tools::registry::{Names, ToolRegistry},
    tui_gateway::{
        command_discovery::Catalog,
        method_ctx::WithDiscovery,
        methods_tools::{Discovery, LiveSkills, SkillOwner, SkillScope},
    },
};
use client::*;
use fixture::{json, root, Value};
use std::cell::Cell;
use tree::*;
const RELOAD: &str = "skills.reload";
const LIST: &str = "commands.catalog";
const RESOLVE: &str = "command.resolve";
const COMPLETE: &str = "complete.slash";
fn params() -> Value {
    json!({"session_id":root()})
}
fn scope() -> SkillScope {
    SkillScope {
        subject: "owner".into(),
        profile: "work".into(),
        session: root(),
        generation: 4,
        platform: "tui".into(),
        project: None,
    }
}
#[derive(Default)]
struct Source {
    tree: Tree,
    reads: usize,
    mode: &'static str,
    stale: bool,
}
impl SkillOwner for Source {
    fn current(&self, s: &SkillScope) -> bool {
        !self.stale && s == &scope()
    }
    fn inputs(&mut self, _: &SkillScope) -> ControlResult<SkillInputs> {
        self.reads += 1;
        let mut input = self.tree.inputs();
        match self.mode {
            "revoke" => self.stale = true,
            "source_error" => return Err(AuthorityRefusal::new("storage_unavailable")),
            "platform" => input.availability.platform = Some("other".into()),
            "project" => input.roots.cwd = Some(self.tree.project()),
            "invalid_root" => input.roots.local = "relative".into(),
            "plug_error" => {
                input
                    .plugins
                    .insert("Addon".into(), PathBuf::from("outside"));
            }
            "native" => input.interactive = false,
            "disabled" => {
                input.availability.disabled.insert("first_step".into());
            }
            "disabled_plugin" => {
                input.disabled_plugins.insert("Addon".into());
            }
            _ => (),
        }
        Ok(input)
    }
    fn usage(&self, _: &SkillScope, name: &str) -> u64 {
        if name == "first-step" {
            7
        } else {
            0
        }
    }
    fn origin(&self, _: &SkillScope, name: &str) -> Option<String> {
        (self.mode == "bundled" && name == "addon:alpha").then(|| "bundled".into())
    }
}
#[derive(Default)]
struct Guard {
    checks: Cell<usize>,
    deny_after: Option<usize>,
}
impl Handler for Guard {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        self.checks.set(self.checks.get() + 1);
        sid == root() && self.deny_after.is_none_or(|n| self.checks.get() <= n)
    }
    fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
        true
    }
    fn call(&mut self, _: &AuthorityConnection, m: &str, _: &Value) -> ControlResult {
        panic!("unhandled call {m}")
    }
}
struct Harness {
    t: Transport,
    source: Source,
    live: LiveSkills,
    guard: Guard,
}
impl Harness {
    fn new(seed: bool) -> Self {
        let mut base = Catalog::default();
        assert!(base.add("internal", "built in", "Core", &["reserved"], &["sub"]));
        if seed {
            assert!(base.skill("gone", "prior description", 5, "local"))
        }
        let mut t = link();
        let r = rpc(&mut t, &mut Host::default(), "session.resume", params());
        assert!(r["result"].is_object(), "{r}");
        let source = Source::default();
        source.tree.add("skills/first", "first_step");
        source.tree.add("skills/second", "internal");
        source.tree.add("skills/third", "reserved");
        source.tree.add("plugins/a", "alpha");
        Self {
            t,
            source,
            guard: Guard::default(),
            live: LiveSkills::new(scope(), base).unwrap(),
        }
    }
    fn send(&mut self, m: &str, p: Value) -> Value {
        let catalog = Catalog::default();
        let registry = ToolRegistry::default();
        let names = Names::new();
        let id = root();
        let discovery = Discovery::new(
            "owner",
            "work",
            Some(&id),
            &catalog,
            &registry,
            &names,
            &names,
        )
        .with_skills(&mut self.live, &mut self.source)
        .unwrap();
        rpc(
            &mut self.t,
            &mut WithDiscovery::new(&mut self.guard, discovery),
            m,
            p,
        )
    }
    fn ok(&mut self, m: &str, p: Value) -> Value {
        let mut r = self.send(m, p);
        assert!(r["error"].is_null(), "{m} {r}");
        r["result"].take()
    }
    fn reload(&mut self) -> Value {
        self.ok(RELOAD, params())
    }
    fn catalog(&mut self) -> Value {
        self.ok(LIST, params())
    }
    fn invoke(&self, line: &str) -> Option<String> {
        self.live
            .invoke(&actor(&["read", "submit"]), &self.source, line)
            .unwrap()
            .map(|i| i.message)
    }
}
impl Connection for Harness {
    fn call(&mut self, m: &str, p: Value) -> Result<Value, GatewayClientError> {
        let mut r = self.send(m, p);
        if let Some(reason) = r["error"]["message"].as_str() {
            return Err(GatewayClientError {
                message: reason.into(),
                detail: None,
            });
        }
        Ok(r["result"].take())
    }
}
impl Authorized for Harness {
    fn permits(&self, m: &str, p: &Value) -> bool {
        matches!(m, RELOAD | LIST) && p["session_id"] == root()
    }
    fn epoch(&self) -> u64 {
        1
    }
}
fn check(seed: bool, case: &'static str) {
    let mut h = Harness::new(seed);
    let initial = h.catalog();
    assert_eq!(initial["skill_count"], usize::from(seed));
    assert_eq!(h.source.reads, 0);
    let result = h.reload();
    assert_eq!(result["result"]["total"], 2, "{result}");
    assert_eq!(result["result"]["commands"], 2);
    assert_eq!(
        result["result"]["added"],
        json!([{"name":"addon:alpha","description":"about alpha"},{"name":"first-step","description":"about first_step"}])
    );
    assert_eq!(
        result["result"]["removed"].as_array().unwrap().len(),
        usize::from(seed)
    );
    if seed {
        assert_eq!(
            result["result"]["removed"][0]["description"],
            "prior description"
        )
    }
    assert!(result["output"]
        .as_str()
        .unwrap()
        .contains("Added skills:\n  - addon:alpha\n  - first-step"));
    assert!(!result
        .to_string()
        .contains(h.source.tree.0.to_str().unwrap()));
    assert_eq!(h.live.revision(), 1);
    let before = h.catalog();
    assert_eq!(before["skills"]["/first-step"]["usage"], 7);
    assert_eq!(before["skills"]["/addon:alpha"]["origin"], "plugin");
    assert_eq!(before["canon"]["/reserved"], "/internal");
    assert_eq!(before["sub"]["/internal"], json!(["sub"]));
    assert!(before["skills"].get("/gone").is_none());
    assert_eq!(h.source.reads, 1);
    h.source.mode = case;
    match case {
        "no_change" => {
            let r = h.reload();
            assert_eq!(
                r["output"],
                "Reloading skills...\nNo new skills detected.\n2 skill(s) available"
            );
            assert_eq!(
                r["result"]["unchanged"],
                json!(["addon:alpha", "first-step"])
            );
            assert_eq!(h.live.revision(), 2);
            assert_eq!(before, h.catalog())
        }
        "edit" => {
            h.source.tree.write(
                "skills/first",
                "first_step",
                "changed description",
                "",
                "changed body",
            );
            assert!(h.invoke("/first_step").is_none());
            let r = h.reload();
            assert_eq!(r["result"]["added"], json!([]));
            assert_eq!(r["result"]["removed"], json!([]));
            assert_eq!(
                h.ok(RESOLVE, json!({"name":"FIRST_STEP"}))["description"],
                "changed description"
            );
            assert!(h.invoke("/first-step").unwrap().contains("changed body"));
            fs::remove_dir_all(h.source.tree.0.join("skills/first")).unwrap();
            assert_eq!(
                h.reload()["result"]["removed"][0]["description"],
                "changed description"
            )
        }
        "replace" => {
            fs::remove_dir_all(h.source.tree.0.join("skills/first")).unwrap();
            h.source.tree.add("skills/second-new", "replacement");
            let diff = h.reload();
            assert_eq!(diff["result"]["removed"][0]["name"], "first-step");
            assert_eq!(diff["result"]["added"][0]["name"], "replacement");
            assert!(h.send(RESOLVE, json!({"name":"first-step"}))["error"].is_object());
            assert_eq!(
                h.ok(COMPLETE, json!({"text":"/repla"}))["items"][0]["display"],
                "/replacement"
            );
            assert!(h.invoke("/first-step").is_none());
            assert!(h.invoke("/replacement").unwrap().contains(&root()))
        }
        "native" | "disabled_plugin" | "disabled" => {
            let removed = if case == "disabled" {
                "first-step"
            } else {
                "addon:alpha"
            };
            let r = h.reload();
            assert_eq!(r["result"]["removed"][0]["name"], removed);
            assert_eq!(h.catalog()["skill_count"], 1);
            assert!(h.invoke(&format!("/{removed}")).is_none());
            assert!(h.send(RESOLVE, json!({"name":removed}))["error"].is_object())
        }
        "bundled" => {
            h.reload();
            assert_eq!(h.catalog()["skills"]["/addon:alpha"]["origin"], "bundled");
            let items = h.ok(COMPLETE, json!({"text":"/"}));
            assert!(!items.to_string().contains("addon:alpha"));
            assert_eq!(
                h.ok(COMPLETE, json!({"text":"/addon"}))["items"][0]["display"],
                "/addon:alpha"
            )
        }
        "stack" => {
            let out = h.invoke("/first_step /addon:alpha do this").unwrap();
            assert_eq!(out.matches(&root()).count(), 2);
            assert!(out.ends_with("do this"));
            let items = h.ok(COMPLETE, json!({"text":"/first_step /ad"}));
            assert_eq!(items["items"][0]["text"], "/addon:alpha");
            assert_eq!(
                h.ok(RESOLVE, json!({"name":"reserved"}))["canonical"],
                "internal"
            )
        }
        "client_cache" => {
            let mut cache = ClientCache::default();
            cache.read(&mut h, "connection", &root(), 1).unwrap();
            assert_eq!(cache.skills().len(), 2);
            h.source.tree.add("skills/third-new", "extra");
            let view = GatewayProcessView::bind(&root());
            let diff = view.reload_gateway_skills(&mut h, &mut cache).unwrap();
            assert_eq!(diff["total"], 3);
            assert!(cache.skills().is_empty());
            cache.read(&mut h, "connection", &root(), 2).unwrap();
            assert_eq!(cache.skills()["/extra"]["description"], "about extra")
        }
        "source_error" | "invalid_root" | "platform" | "project" | "plug_error" | "revoke"
        | "stale" | "host_revoked" => {
            h.source.tree.add("skills/new", "extra");
            if case == "stale" {
                h.source.stale = true
            }
            if case == "host_revoked" {
                h.guard.deny_after = Some(h.guard.checks.get() + 2)
            }
            let r = h.send(RELOAD, params());
            assert!(r["error"].is_object(), "{r}");
            assert_eq!(h.live.revision(), 1);
            if case == "stale" {
                assert_eq!(h.source.reads, 1)
            }
            if h.source.stale {
                assert!(h.send(LIST, json!({}))["error"].is_object());
                assert!(h.send(RESOLVE, json!({"name":"first_step"}))["error"].is_object());
                assert!(h
                    .live
                    .invoke(&actor(&["read", "submit"]), &h.source, "/first-step")
                    .is_err());
            }
            h.guard.deny_after = None;
            h.source.stale = false;
            assert_eq!(h.catalog(), before);
            assert!(h.invoke("/extra").is_none());
        }
        "invalid" | "cross_profile" | "cross_session" | "detached" | "draining" | "missing" => {
            let mut p = params();
            match case {
                "invalid" => p["roots"] = json!(["other"]),
                "cross_profile" => p["profile"] = json!("other"),
                "cross_session" => p["session_id"] = json!("other"),
                "detached" => {
                    h.ok(
                        "session.detach",
                        json!({"session_id":root(),"subscription_id":"sub"}),
                    );
                }
                "draining" => h.t.draining(true),
                _ => p = json!({}),
            }
            assert!(h.send(RELOAD, p)["error"].is_object());
            assert_eq!(h.source.reads, 1);
            assert_eq!(h.live.revision(), 1);
            if case == "detached" {
                assert!(h.send(LIST, json!({}))["error"].is_object())
            }
        }
        _ => unreachable!(),
    }
}
macro_rules! variants{
 ($($case:ident),*)=>{$(
    mod $case{
       #[test]fn first_scan(){super::check(false,stringify!($case))}
       #[test]fn prior_catalog(){super::check(true,stringify!($case))}
    }
 )*}
}
variants!(
    no_change,
    edit,
    replace,
    native,
    disabled_plugin,
    disabled,
    bundled,
    stack,
    client_cache,
    source_error,
    invalid_root,
    platform,
    project,
    plug_error,
    revoke,
    stale,
    host_revoked,
    invalid,
    cross_profile,
    cross_session,
    detached,
    draining,
    missing
);

#[test]
fn capabilities_separate_discovery_reload_and_invocation() {
    let mut h = Harness::new(false);
    h.reload();
    let read = actor(&["read"]);
    let submit = actor(&["read", "submit"]);
    let control = actor(&["read", "control"]);
    assert!(h.live.invoke(&read, &h.source, "/first-step").is_err());
    assert!(h.live.invoke(&control, &h.source, "/first-step").is_err());
    assert!(h
        .live
        .invoke(&submit, &h.source, "/first-step")
        .unwrap()
        .is_some());
    let catalog = Catalog::default();
    let registry = ToolRegistry::default();
    let names = Names::new();
    let id = root();
    let mut discovery = Discovery::new(
        "owner",
        "work",
        Some(&id),
        &catalog,
        &registry,
        &names,
        &names,
    )
    .with_skills(&mut h.live, &mut h.source)
    .unwrap();
    assert_eq!(
        discovery.call(&read, LIST, &params()).unwrap()["skill_count"],
        2
    );
    for a in [&read, &submit] {
        assert_eq!(
            discovery.reload_skills(a, &params()).unwrap_err().reason,
            "permission_denied"
        )
    }
    assert_eq!(
        discovery.reload_skills(&control, &params()).unwrap()["result"]["total"],
        2
    );
    assert_eq!(h.source.reads, 2);
}
#[test]
fn mounting_a_different_scope_never_publishes_commands() {
    let mut h = Harness::new(true);
    let catalog = Catalog::default();
    let registry = ToolRegistry::default();
    let names = Names::new();
    let id = root();
    for (owner, profile, session) in [
        ("other", "work", Some(id.as_str())),
        ("owner", "else", Some(id.as_str())),
        ("owner", "work", Some("other")),
        ("owner", "work", None),
    ] {
        assert!(
            Discovery::new(owner, profile, session, &catalog, &registry, &names, &names)
                .with_skills(&mut h.live, &mut h.source)
                .is_err()
        );
    }
    assert_eq!(h.live.revision(), 0);
    assert_eq!(h.source.reads, 0)
}
#[test]
fn no_legacy_rescan_or_implicit_profile_selection() {
    let mut h = Harness::new(false);
    let reply = rpc(&mut h.t, &mut h.guard, RELOAD, params());
    assert_eq!(reply["error"]["message"], "unknown_method");
    assert_eq!(h.source.reads, 0)
}
#[test]
fn independent_catalogs_keep_distinct_content() {
    let mut a = Harness::new(false);
    let mut b = Harness::new(false);
    b.source.tree.write(
        "skills/first",
        "first_step",
        "other description",
        "",
        "other content",
    );
    a.reload();
    b.reload();
    assert!(b.invoke("/first-step").unwrap().contains("other content"));
    assert!(!a.invoke("/first-step").unwrap().contains("other content"));
    a.source.mode = "disabled";
    a.reload();
    assert_eq!(a.catalog()["skill_count"], 1);
    assert_eq!(b.catalog()["skill_count"], 2);
    assert_eq!(b.live.revision(), 1);
}
#[test]
fn failed_reload_preserves_client_catalog() {
    let mut h = Harness::new(false);
    h.reload();
    let mut cache = ClientCache::default();
    cache.read(&mut h, "connection", &root(), 1).unwrap();
    let prior = cache.skills().clone();
    h.source.mode = "source_error";
    assert!(GatewayProcessView::bind(&root())
        .reload_gateway_skills(&mut h, &mut cache)
        .is_err());
    assert_eq!(cache.skills(), &prior)
}
