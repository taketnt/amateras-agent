#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/plugin_installation.rs"]
mod data;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    amateras_platform::{
        host::facts::Facts,
        resolver::{app::Local, core::LookupContext},
    },
    hermes_cli::{
        config_store::ConfigPatch,
        plugin_catalog_presence::{Catalog, Manifests},
        plugins_admission::{AdmissionRefused, Publisher, Selection},
        plugins_cmd_install::PluginHost,
    },
    tools::registry::Names,
    tui_gateway::methods_tools::{
        InstalledPlugins, PluginMaintenance, PluginOwner, WithPluginPreferences,
    },
};
use client::{
    actor, link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Handler, Host,
};
use fixture::{json, Value};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
};
const METHOD: &str = "plugins.manage";
struct Owner<'a> {
    mode: &'a str,
    state: Value,
    reads: Cell<usize>,
    checks: Cell<u64>,
    authorized: Vec<Value>,
    saved: Vec<Value>,
    refreshed: Vec<String>,
}
impl Publisher for Owner<'_> {
    fn resolve_authorized_dir(&self, _: &Path) -> Result<PathBuf, AdmissionRefused> {
        panic!()
    }
    fn candidate_members(
        &self,
        _: Option<&Path>,
        _: &Names,
        _: &Names,
        _: &[PathBuf],
    ) -> Result<Vec<PathBuf>, AdmissionRefused> {
        panic!()
    }
    fn publish_explicit(&mut self, p: &Value) -> Result<(), AdmissionRefused> {
        assert_eq!(Some(p), self.authorized.last());
        assert_eq!(p["generation"], self.state["generation"]);
        if self.mode == "conflict" {
            return Err(AdmissionRefused::Refused("PRIVATE".into()));
        }
        self.saved.push(p.clone());
        self.state["generation"] = json!(self.state["generation"].as_u64().unwrap() + 1);
        Ok(())
    }
}
impl PluginHost for Owner<'_> {
    fn snapshot(&self) -> Result<Value, &'static str> {
        self.reads.set(self.reads.get() + 1);
        if self.mode == "unavailable" {
            return Err("PRIVATE");
        }
        Ok(self.state.clone())
    }
    fn authorize(&mut self, p: &Value) -> bool {
        self.authorized.push(p.clone());
        if self.mode == "race" {
            self.state["staged"]["exa"]["digest"] = json!("f".repeat(40))
        }
        self.mode != "deny"
    }
}
impl PluginMaintenance for Owner<'_> {
    fn record_checks(&mut self, _: u64, _: &[Value]) -> ControlResult<()> {
        panic!()
    }
    fn refresh(&mut self, p: &Value, inventory: &mut InstalledPlugins) -> bool {
        assert_eq!(Some(p), self.saved.last());
        let name = p["name"].as_str().unwrap();
        self.refreshed.push(name.into());
        if p["action"] == "install" {
            inventory.entries.push(json!({"name":name,"source":"git"}));
            if p["requested_enable"] == true && self.mode != "deferred" {
                inventory.selection.enabled.insert(name.into());
            }
        }
        self.mode == "live"
    }
}
impl PluginOwner for Owner<'_> {
    fn maintenance(&mut self) -> Option<&mut dyn PluginMaintenance> {
        if self.mode == "unmounted" {
            None
        } else {
            Some(self)
        }
    }
    fn generation(&self, _: &AuthorityConnection) -> ControlResult<u64> {
        self.checks.set(self.checks.get() + 1);
        if self.mode == "retired" || (self.mode == "revoke" && !self.authorized.is_empty()) {
            return Err(AuthorityRefusal::new("runtime_retired"));
        }
        Ok(if self.mode == "stale" {
            self.checks.get()
        } else {
            1
        })
    }
    fn approve_patch(&mut self, _: &AuthorityConnection, _: &ConfigPatch) -> ControlResult<()> {
        panic!()
    }
    fn approve_toggle(
        &mut self,
        _: &AuthorityConnection,
        _: &str,
        _: bool,
        _: bool,
    ) -> ControlResult<Selection> {
        panic!()
    }
    fn toggled(&mut self, _: &str, _: bool) -> bool {
        panic!()
    }
    fn settings_saved(&mut self, _: &str, _: &[String], _: Option<&str>, _: &Names) {
        panic!()
    }
    fn policy_saved(&mut self, _: bool, _: bool) {
        panic!()
    }
}

fn exercise(mode: &str, action: &str) {
    let home = temp::Temp::new();
    let mut host = Host::default();
    let mut plugins = InstalledPlugins::default();
    let mut state = data::inventory();
    let mut removed = vec![];
    let mut params = data::request();
    if action == "remove_desktop" {
        params = json!({"name":"exa"});
        state["desktop_installed"]["exa"] = data::old();
    }
    params["action"] = json!(action);
    match mode {
        "other_profile" => params["profile"] = json!("else"),
        "extra" => params["values"] = json!({"files":["PRIVATE"]}),
        "missing" => params = json!({"action":action}),
        "wrong_ref" => params["ref"] = json!("e".repeat(40)),
        "missing_ref" => {
            params.as_object_mut().unwrap().remove("ref");
        }
        "moved" => params["inspected_sha"] = json!("d".repeat(40)),
        "bad_hash" | "consent" => {
            let hash = amateras_agent::hermes_cli::plugin_capabilities::capability_disclosure(
                &state["staged"]["exa"]["manifest"],
            );
            params["capability_consent"] = json!({"sha":params["ref"],"hash":hash["hash"]});
            if mode == "bad_hash" {
                params["capability_consent"]["hash"] = json!("PRIVATE")
            }
        }
        "disabled" => params["enable"] = json!(false),
        "withdrawn" => removed.push(json!({"name":"exa"})),
        "unverified" => state["staged"]["exa"]["verified"] = json!(false),
        "dangerous" => {
            state["staged"]["exa"]["scan"] = json!("dangerous");
            params["force"] = json!(true);
        }
        "agent_only" => state["staged"]["exa"]["files"] = json!(["plugin.json"]),
        "desktop_only" => state["staged"]["exa"]["files"] = json!(["plugin.js"]),
        "no_payload" => state["staged"]["exa"]["files"] = json!(["plugin.yaml"]),
        "unreadable" => state["staged"]["exa"]["files"] = Value::Null,
        "bundled" => plugins
            .entries
            .push(json!({"name":"exa","source":"bundled"})),
        "exists" => {
            if action == "install" {
                state["installed"]["exa"] = json!({"owned":true})
            } else {
                state["desktop_installed"]["exa"] = data::old()
            }
        }
        "paired" | "unpair" => {
            state["desktop_installed"]["exa"]["package"] = json!("exa");
            params["force"] = json!(mode == "unpair");
        }
        "link" => state["desktop_installed"]["exa"]["regular"] = json!(false),
        "traversal" => params["name"] = json!("../exa"),
        _ => {}
    }
    let mut owner = Owner {
        mode,
        state,
        reads: Cell::new(0),
        checks: Cell::new(0),
        authorized: vec![],
        saved: vec![],
        refreshed: vec![],
    };
    let facts = Facts {
        os_family: "darwin".into(),
        native_arch: "arm64".into(),
        cpu_model: String::new(),
        cpu_vendor: String::new(),
        ram_total_bytes: None,
        gpu_class: String::new(),
        nvidia_gpus: vec![],
    };
    let mut mount = WithPluginPreferences {
        host: &mut host,
        owner: &mut owner,
        home: &home.0,
        profile: if mode == "profile" { "else" } else { "work" },
        subject: if mode == "subject" { "else" } else { "owner" },
        locked: &[],
        installed: &mut plugins,
        removed: &removed,
        catalog: Catalog {
            entries: &[data::pin()],
            manifests: &Manifests::default(),
            facts: &facts,
            context: &LookupContext::default(),
            host: &Local,
            interactive: false,
            allow_probe: &|_, _| panic!(),
        },
    };
    if matches!(mode, "readonly" | "no_read") {
        let a = actor(if mode == "readonly" {
            &["read"]
        } else {
            &["control"]
        });
        let result = mount.plugin_preferences(&a, &params);
        assert_eq!(result.is_ok(), mode == "readonly" && action == "inspect");
        assert!(owner.authorized.is_empty());
        return;
    }
    let mut t = link();
    let response = rpc(&mut t, &mut mount, METHOD, params);
    assert!(!response.to_string().contains("PRIVATE"), "{response}");

    let result = &response["result"];
    if action == "inspect"
        && matches!(
            mode,
            "normal"
                | "agent_only"
                | "desktop_only"
                | "unreadable"
                | "wrong_ref"
                | "withdrawn"
                | "no_payload"
                | "unverified"
        )
    {
        assert_eq!(owner.reads.get(), 1);
        assert!(owner.authorized.is_empty() && owner.saved.is_empty());
        if matches!(mode, "normal" | "agent_only" | "desktop_only") {
            assert_eq!(result["ok"], true, "{response}");
            assert_eq!(result["agent"], mode != "desktop_only");
            assert_eq!(result["desktop"], mode != "agent_only");
            assert_eq!(result["sha"], "a".repeat(40));
            if mode == "normal" {
                assert_eq!(
                    result["capabilities"]["declared"],
                    json!(["tools.override"])
                )
            }
        } else {
            assert_eq!(result["ok"], false, "{response}");
            assert!(result.get("sha").is_none());
        }
        return;
    }
    let error = &response["error"];
    if !matches!(
        mode,
        "normal" | "live" | "disabled" | "deferred" | "consent" | "unpair" | "missing_ref"
    ) || (mode == "missing_ref" && action == "install_desktop")
    {
        assert!(error.is_object(), "{mode}: {response}");
        assert!(owner.saved.is_empty() && owner.refreshed.is_empty());
        let reason = match mode {
            "wrong_ref" | "moved" | "bad_hash" | "missing_ref" => "source_moved",
            "race" if action != "remove_desktop" => "source_moved",
            "exists" | "bundled" => "exists",
            "paired" => "paired_desktop",
            _ => return,
        };
        assert_eq!(error["code"], 5026, "{mode}: {response}");
        assert_eq!(error["data"]["reason"], reason);
        return;
    }
    assert_eq!(result["ok"], true, "{response}");
    assert_eq!(owner.reads.get(), 2);
    assert_eq!(owner.saved.len(), 1);
    assert_eq!(owner.refreshed, ["exa"]);
    let plan = &owner.saved[0];
    assert_eq!(plan["action"], action);
    assert_eq!(result["plugin_name"], "exa");
    match action {
        "install" => {
            let enabled = !matches!(mode, "disabled" | "deferred");
            assert_eq!(result["enabled"], enabled);
            assert_eq!(result["gateway_reloaded"], mode == "live");
            assert_eq!(result["restart_required"], enabled && mode != "live");
            assert_eq!(plan["requested_enable"], mode != "disabled");
            assert_eq!(plan["grant_capabilities"], false);
            assert_eq!(plan.get("capability_consent").is_some(), mode == "consent");
        }
        "install_desktop" => {
            assert_eq!(result["paired_with_agent"], true);
            assert_eq!(result["path"], "/profile/desktop-plugins/exa");
            assert_eq!(plan["layout"], "desktop");
        }
        "remove_desktop" => {
            assert_eq!(result["unpaired_from"].is_string(), mode == "unpair");
            assert!(result.get("sha").is_none());
        }
        _ => panic!(),
    }
}

macro_rules! cases{($suite:ident,$($mode:ident),*)=>{mod $suite{
    $(#[test]fn $mode(){super::exercise(stringify!($mode),stringify!($suite))})*
}}}
cases!(
    inspect,
    normal,
    agent_only,
    desktop_only,
    no_payload,
    unreadable,
    wrong_ref,
    withdrawn,
    unverified,
    readonly,
    no_read,
    profile,
    subject,
    other_profile,
    extra,
    missing,
    retired,
    stale,
    unmounted
);
cases!(
    install,
    normal,
    live,
    disabled,
    deferred,
    consent,
    missing_ref,
    bad_hash,
    moved,
    wrong_ref,
    desktop_only,
    withdrawn,
    unverified,
    dangerous,
    exists,
    bundled,
    readonly,
    no_read,
    profile,
    subject,
    other_profile,
    missing,
    extra,
    retired,
    stale,
    unmounted,
    unavailable,
    deny,
    conflict,
    race,
    revoke
);
cases!(
    install_desktop,
    normal,
    wrong_ref,
    missing_ref,
    agent_only,
    withdrawn,
    unverified,
    dangerous,
    exists,
    readonly,
    no_read,
    profile,
    subject,
    other_profile,
    extra,
    missing,
    retired,
    stale,
    unmounted,
    unavailable,
    deny,
    conflict,
    race,
    revoke
);
cases!(
    remove_desktop,
    normal,
    paired,
    unpair,
    link,
    traversal,
    readonly,
    no_read,
    profile,
    subject,
    other_profile,
    extra,
    missing,
    retired,
    stale,
    unmounted,
    unavailable,
    deny,
    conflict,
    race,
    revoke
);
