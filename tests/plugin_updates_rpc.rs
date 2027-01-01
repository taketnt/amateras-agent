#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/plugin_updates.rs"]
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
    recorded: Vec<Value>,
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
        if self.mode == "conflict" || (self.mode == "mixed" && p["name"] == "exa") {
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
        let mut state = self.state.clone();
        if self.reads.get() > 1 {
            match self.mode {
                "pin_later" => state["installed"]["exa"]["held_with_ref"] = json!(true),
                "replace" => state["staged"]["exa"]["digest"] = json!("d".repeat(64)),
                _ => {}
            }
        }
        Ok(state)
    }
    fn authorize(&mut self, p: &Value) -> bool {
        self.authorized.push(p.clone());
        if self.mode == "race" {
            self.state["installed"]["exa"]["revision"] = json!("f".repeat(40))
        }
        self.mode != "deny"
    }
}
impl PluginMaintenance for Owner<'_> {
    fn record_checks(&mut self, g: u64, rows: &[Value]) -> ControlResult<()> {
        assert_eq!(g, 1);
        if self.mode == "cache_error" {
            return Err(AuthorityRefusal::new("cache_unavailable"));
        }
        self.recorded = rows.to_vec();
        Ok(())
    }
    fn refresh(&mut self, p: &Value, inventory: &mut InstalledPlugins) -> bool {
        assert_eq!(Some(p), self.saved.last());
        let name = p["name"].as_str().unwrap();
        self.refreshed.push(name.into());
        if p["action"] == "remove" {
            inventory.entries.retain(|e| e["name"] != name)
        } else {
            inventory.installs.get_mut(name).unwrap()["sha"] = p["revision"].clone()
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
    let names: &[&str] = if mode == "mixed" {
        &["exa", "kanban", "line", "slack", "teams", "a2a"]
    } else {
        &["exa"]
    };
    let mut state = data::state(names);
    for name in names.iter().copied() {
        plugins
            .entries
            .push(json!({"name":name,"source":"git","install_dir":format!("plugins/{name}")}));
        plugins.installs.insert(
            name.into(),
            json!({"repo":state["installed"][name]["source"],"sha":"a".repeat(40),
            "update_target":"PRIVATE"}),
        );
    }
    let mut removed = vec![];
    let mut params = json!({"action":action});
    if matches!(action, "update" | "remove") {
        params["name"] = json!(" exa ")
    }
    match mode {
        "mixed" => {
            state["staged"]["kanban"]["manifest"]["provides_hooks"] = json!(["pre"]);
            state["staged"]["line"]["scan"] = json!("caution");
            state["installed"]["slack"]["pinned"] = json!(true);
            state["staged"]["teams"]["revision"] = json!("a".repeat(40));
        }
        "missing" => params["name"] = json!("missing"),
        "other_profile" => params["profile"] = json!("test"),
        "extra" => params["identifier"] = json!("PRIVATE"),
        "bundled" => plugins.entries[0]["source"] = json!("bundled"),
        "stale_hint" => plugins.installs.get_mut("exa").unwrap()["sha"] = json!("d".repeat(40)),
        "withdrawn" => removed.push(json!({"repo":"https://example.org/org/exa.git"})),
        "current" => state["staged"]["exa"]["revision"] = json!("a".repeat(40)),
        "pinned" => state["installed"]["exa"]["pinned"] = json!(true),
        "dirty" => state["installed"]["exa"]["dirty"] = json!(true),
        "active" => {
            state["installed"]["exa"]["running"] = json!(true);
            params["force"] = json!(true);
        }
        "not_owned" => state["installed"]["exa"]["owned"] = json!(false),
        "incomplete" => state["installed"]["exa"]["ownership_complete"] = json!(false),
        "suspicious" | "force" | "dangerous" => {
            state["staged"]["exa"]["scan"] = json!(if mode == "dangerous" {
                "dangerous"
            } else {
                "caution"
            });
            params["force"] = json!(mode != "suspicious");
        }
        "accept" | "consent" => {
            state["staged"]["exa"]["manifest"]["provides_tools"] = json!(["find"]);
            params["accept_capabilities"] = json!(mode == "accept")
        }
        "shared" => {
            state["installed"]["exa"]["aliases"] = json!(["other", "old"]);
            state["installed"]["exa"]["remaining_keys"] = json!(["other"]);
            state["mcp_owners"] = json!({"a":"exa","b":"other","c":"old"});
            state["installed"]["exa"]["portable_servers"] = json!(["b", "new"]);
            state["installed"]["exa"]["toolset_shared"] = json!(true)
        }
        _ => {}
    }
    let mut owner = Owner {
        mode,
        state,
        reads: Cell::new(0),
        checks: Cell::new(0),
        authorized: vec![],
        saved: vec![],
        recorded: vec![],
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
            entries: &[],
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
        assert_eq!(result.is_ok(), mode == "readonly" && action == "check");
        assert!(owner.authorized.is_empty());
        return;
    }
    let mut t = link();
    let response = rpc(&mut t, &mut mount, METHOD, params);
    assert!(!response.to_string().contains("PRIVATE"), "{response}");
    if !matches!(
        mode,
        "normal"
            | "live"
            | "mixed"
            | "force"
            | "dangerous"
            | "suspicious"
            | "accept"
            | "consent"
            | "current"
            | "pin_later"
            | "replace"
            | "shared"
            | "stale_hint"
    ) {
        assert!(response.get("error").is_some(), "{mode}: {response}");
        assert!(owner.saved.is_empty() && owner.refreshed.is_empty());
        return;
    }
    let result = &response["result"];
    assert!(result.is_object(), "{mode}: {response}");
    if action == "check" || action == "remove" {
        let list = rpc(&mut t, &mut mount, METHOD, json!({}));
        if action == "check" {
            assert_eq!(list["result"]["plugins"], result["plugins"])
        } else {
            assert_eq!(list["result"]["plugins"], json!([]))
        }
    }
    match action {
        "check" => {
            assert_eq!(owner.reads.get(), 1);
            assert_eq!(owner.recorded.len(), 1);
            assert_eq!(result["check_results"][0]["latest"], "b".repeat(40));
            let row = &result["plugins"][0];
            if mode == "stale_hint" {
                assert!(row.get("update_target").is_none())
            } else {
                assert_eq!(row["update_target"], "b".repeat(40))
            }
            assert!(owner.authorized.is_empty());
        }
        "update" => {
            match mode {
                "consent" => assert_eq!(result["delta"], json!({"tools":["find"]})),
                "dangerous" | "suspicious" => assert_eq!(result["scan_blocked"], true),
                "current" => assert_eq!(result["unchanged"], true),
                _ => {
                    assert_eq!(result["gateway_reloaded"], mode == "live");
                    assert_eq!(result["restart_required"], mode != "live");
                    assert_eq!(owner.saved[0]["action"], "update");
                    assert_eq!(owner.saved[0]["grant_capabilities"], false);
                    assert_eq!(owner.refreshed, ["exa"]);
                    return;
                }
            }
            assert!(owner.authorized.is_empty())
        }
        "remove" => {
            assert_eq!(owner.saved[0]["preserve_shared_settings"], true);
            if mode == "shared" {
                assert_eq!(owner.saved[0]["forget_aliases"], json!(["exa", "old"]));
                assert_eq!(
                    owner.saved[0]["forget_mcp_servers"],
                    json!(["a", "c", "new"])
                );
                assert_eq!(owner.saved[0]["disable_exclusive_toolset"], false);
            }
        }
        "update_all" => match mode {
            "mixed" => {
                assert_eq!(result["current"], 1);
                assert_eq!(result["skipped"][0]["name"], "slack");
                let statuses: Vec<_> = result["results"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["status"].as_str().unwrap())
                    .collect();
                assert_eq!(
                    statuses,
                    ["updated", "failed", "needs_review", "needs_review"]
                );
                assert_eq!(owner.authorized.len(), 2);
                assert_eq!(owner.refreshed, ["a2a"]);
            }
            "pin_later" => {
                assert_eq!(result["skipped"][0]["name"], "exa");
                assert!(owner.authorized.is_empty())
            }
            "replace" => {
                assert_eq!(result["results"][0]["status"], "failed");
                assert!(owner.authorized.is_empty())
            }
            _ => assert_eq!(result["results"][0]["status"], "updated"),
        },
        _ => panic!(),
    }
}
macro_rules! cases{($suite:ident,$($mode:ident),*)=>{mod $suite{
    $(#[test]fn $mode(){super::exercise(stringify!($mode),stringify!($suite))})*
}}}
cases!(
    check,
    normal,
    stale_hint,
    cache_error,
    readonly,
    no_read,
    profile,
    subject,
    other_profile,
    extra,
    retired,
    stale,
    unavailable,
    unmounted
);
cases!(
    update,
    normal,
    live,
    force,
    dangerous,
    suspicious,
    consent,
    accept,
    current,
    pinned,
    dirty,
    withdrawn,
    active,
    bundled,
    not_owned,
    missing,
    profile,
    subject,
    other_profile,
    readonly,
    no_read,
    extra,
    retired,
    stale,
    unavailable,
    deny,
    conflict,
    race,
    revoke,
    unmounted
);
cases!(
    update_all,
    normal,
    mixed,
    pin_later,
    replace,
    readonly,
    no_read,
    profile,
    subject,
    other_profile,
    extra,
    retired,
    stale,
    unavailable,
    cache_error,
    unmounted
);
cases!(
    remove,
    normal,
    shared,
    incomplete,
    active,
    bundled,
    not_owned,
    missing,
    profile,
    subject,
    other_profile,
    readonly,
    no_read,
    extra,
    retired,
    stale,
    unavailable,
    deny,
    conflict,
    race,
    revoke,
    unmounted
);
