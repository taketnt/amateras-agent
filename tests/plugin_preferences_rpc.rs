#[path = "transfer/branch_client.rs"]
pub mod client;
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
        config_backend::read_config_doc,
        config_store::ConfigPatch,
        plugin_catalog_presence::{Catalog, Manifests},
        plugins_admission::{AdmissionRefused, Publisher, Selection},
    },
    tools::registry::Names,
    tui_gateway::{
        methods_tools::{InstalledPlugins, PluginOwner, WithPluginPreferences},
        methods_tools_plugin_servers::Server,
    },
};
use client::{
    actor, link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Handler, Host,
};
use fixture::{json, Value};
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};
const METHOD: &str = "plugins.manage";
struct Owner<'a> {
    mode: &'a str,
    home: &'a Path,
    checks: Cell<usize>,
    approvals: usize,
    publications: Vec<Value>,
    events: Vec<Value>,
    selection: (Names, Names),
}
impl Owner<'_> {
    fn approve(&mut self) -> ControlResult<()> {
        self.approvals += 1;
        if self.mode == "deny" {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        if self.mode == "race" {
            fs::write(self.home.join("config.yaml"), "external: true\n").unwrap()
        }
        Ok(())
    }
}
impl Publisher for Owner<'_> {
    fn resolve_authorized_dir(&self, p: &Path) -> Result<PathBuf, AdmissionRefused> {
        assert_eq!(p, self.home);
        Ok(p.into())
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
        assert_eq!(p["expected_config"], "v1");
        assert_eq!(p["home"], self.home.to_str().unwrap());
        if self.mode == "dependency" {
            return Err(AdmissionRefused::DependencyConflict {
                cause: "PRIVATE".into(),
                plugin: None,
            });
        }
        if self.mode == "revision" {
            return Err(AdmissionRefused::SelectionRaced("PRIVATE".into()));
        }
        self.publications.push(p.clone());
        Ok(())
    }
}
impl PluginOwner for Owner<'_> {
    fn generation(&self, a: &AuthorityConnection) -> ControlResult<u64> {
        assert_eq!(a.profile(), "work");
        self.checks.set(self.checks.get() + 1);
        if self.mode == "retired" {
            return Err(AuthorityRefusal::new("runtime_retired"));
        }
        Ok(if self.mode == "stale" {
            self.checks.get() as u64
        } else {
            7
        })
    }
    fn approve_patch(&mut self, _: &AuthorityConnection, patch: &ConfigPatch) -> ControlResult<()> {
        assert!(patch.unset.is_empty());
        assert!(patch
            .set
            .keys()
            .all(|k| k.starts_with("plugins.entries.") || k == "plugins.auto_apply"));
        self.approve()
    }
    fn approve_toggle(
        &mut self,
        _: &AuthorityConnection,
        key: &str,
        enable: bool,
        force: bool,
    ) -> ControlResult<Selection> {
        self.approve()?;
        assert_eq!(key, "exa");
        if !enable && self.mode == "running" && !force {
            return Err(AuthorityRefusal::new("in_use"));
        }
        let mut enabled = self.selection.0.clone();
        if self.mode == "inventory" {
            enabled.insert("line".into());
        }
        Ok(Selection {
            enabled,
            disabled: self.selection.1.clone(),
            expected_config: (self.mode != "unversioned").then(|| "v1".into()),
            ..Default::default()
        })
    }
    fn toggled(&mut self, key: &str, enabled: bool) -> bool {
        assert_eq!(self.publications.len(), 1);
        self.events.push(json!([key, enabled]));
        self.mode == "reload"
    }
    fn settings_saved(
        &mut self,
        key: &str,
        written: &[String],
        event: Option<&str>,
        servers: &Names,
    ) {
        let doc = read_config_doc(self.home).unwrap();
        assert_eq!(
            doc["plugins"]["entries"][key]["settings"]["ui"]["room"],
            "general"
        );
        self.events.push(json!([key, written, event, servers]));
    }
    fn policy_saved(&mut self, enabled: bool, cleared: bool) {
        self.events.push(json!([enabled, cleared]));
    }
}
fn fixture(key: &str) -> InstalledPlugins {
    let mut x = InstalledPlugins {
        entries: vec![
            json!({"name":"exa","key":key,"source":"git","portable":true,
        "install_dir":"plugins/exa","manifest":{"config_schema":{"ui.room":{"type":"string"},
        "secret":{"type":"secret","default":"PRIVATE"},"count":{"type":"number"}},
        "extensions":{"com.nousresearch.hermes":{"servers":{"Docs":{},"other":{},"unknown":{}}}}}}),
        ],
        ..Default::default()
    };
    x.installs.insert(
        key.into(),
        json!({"repo":"https://github.com/org/exa","catalog_name":"alias"}),
    );
    for (name, owner) in [("docs", key), ("other", "line")] {
        x.runtime.servers.insert(
            name.into(),
            Server {
                owner: owner.into(),
                ..Default::default()
            },
        );
    }
    x
}
fn exercise(mode: &str, action: &str) {
    let home = temp::Temp::new();
    let file = home.0.join("config.yaml");
    let checks = home.0.join("plugin-update-checks");
    fs::create_dir(&checks).unwrap();
    let marker = checks.join("last-run");
    fs::write(&marker, "marker").unwrap();
    let initial = "untouched: true\nplugins:\n  auto_apply: false\n  auto_update_check_hours: 12\n";
    if mode != "fresh" {
        fs::write(
            &file,
            if mode == "broken" {
                "bad: [\nPRIVATE"
            } else {
                initial
            },
        )
        .unwrap()
    }
    let before = fs::read(&file).ok();
    let key = if mode == "nested" { "web/exa" } else { "exa" };
    let mut installed = fixture(key);
    let disabling = matches!(mode, "disable" | "running" | "force");
    if disabling || mode == "unchanged" {
        installed.selection.enabled.insert(key.into());
    }
    let mut owner = Owner {
        mode,
        home: &home.0,
        checks: Cell::new(0),
        approvals: 0,
        publications: vec![],
        events: vec![],
        selection: (
            installed.selection.enabled.clone(),
            installed.selection.disabled.clone(),
        ),
    };
    let mut p = match action {
        "toggle" => {
            json!({"action":action,"name":"alias","enable":!disabling,"force":mode=="force"})
        }
        "settings" => json!({"action":action,"key":key,"values":{"ui.room":"general","count":4}}),
        _ => json!({"action":action,"enable":mode!="off"}),
    };
    let mut removed = vec![];
    match mode {
        "bad_profile" => p["profile"] = json!("other"),
        "unrelated" => p["repo"] = json!("PRIVATE"),
        "unknown" => {
            p["key"] = json!("missing");
        }
        "secret" => p["values"]["secret"] = json!("PRIVATE"),
        "undeclared" => p["values"]["unexpected"] = json!("PRIVATE"),
        "wrong_type" => p["values"]["count"] = json!("PRIVATE"),
        "force_on" => p["force"] = json!(true),
        "withdrawn" => removed.push(json!({"repo":"https://github.com/org/exa.git"})),
        "revoked" => installed.entries[0]["revoked"] = json!(true),
        "missing_enable" | "read" => {
            p.as_object_mut().unwrap().remove("enable");
        }
        _ => {}
    }
    let locked = if mode == "locked" {
        vec!["plugins"]
    } else {
        vec![]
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
    let mut host = Host::default();
    let mut mount = WithPluginPreferences {
        host: &mut host,
        owner: &mut owner,
        home: &home.0,
        profile: if mode == "profile" { "else" } else { "work" },
        subject: if mode == "subject" { "else" } else { "owner" },
        locked: &locked,
        installed: &mut installed,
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
    if matches!(mode, "no_control" | "no_read" | "read") {
        let a = actor(if mode == "no_read" {
            &["control"]
        } else {
            &["read"]
        });
        let result = mount.plugin_preferences(&a, &p);
        if mode == "read" {
            assert_eq!(
                result.unwrap(),
                json!({"auto_apply":false,"check_hours":12.0})
            )
        } else {
            assert!(result.is_err())
        }
        assert_eq!(owner.approvals, 0);
        assert_eq!(fs::read(&file).ok(), before);
        return;
    }
    let mut t = link();
    let r = rpc(&mut t, &mut mount, METHOD, p);
    assert!(!r.to_string().contains("PRIVATE"), "{r}");
    if !matches!(
        mode,
        "normal" | "fresh" | "nested" | "disable" | "force" | "unchanged" | "reload" | "off"
    ) {
        assert!(r.get("error").is_some(), "{mode}: {r}");
        assert!(owner.events.is_empty() && owner.publications.is_empty());
        if mode == "race" {
            assert_eq!(fs::read_to_string(&file).unwrap(), "external: true\n")
        } else {
            assert_eq!(fs::read(&file).ok(), before)
        }
        assert!(marker.exists());
        return;
    }
    let value = &r["result"];
    assert!(value.is_object(), "{r}");
    if action != "auto_update" {
        assert_eq!(value["name"], key);
        let list = rpc(&mut t, &mut mount, METHOD, json!({}));
        assert_eq!(list["result"]["plugins"][0], value["plugin"]);
        assert!(marker.exists());
    }
    assert_eq!(owner.approvals, 1);
    match action {
        "settings" => {
            assert_eq!(value["written"], json!(["count", "ui.room"]));
            assert_eq!(value["plugin"]["settings_schema"][2]["value"], "general");
            assert_eq!(owner.events[0][3], json!(["docs"]));
            if mode == "nested" {
                assert!(owner.events[0][2].is_null())
            } else {
                assert!(owner.events[0][2]
                    .as_str()
                    .unwrap()
                    .ends_with("exa.settings.changed"))
            }
        }
        "toggle" => {
            let changed = mode != "unchanged";
            assert_eq!(value["unchanged"], !changed);
            assert_eq!(value["restart_required"], changed && mode != "reload");
            assert_eq!(value["gateway_reloaded"], mode == "reload");
            assert_eq!(
                value["plugin"]["status"],
                if disabling { "disabled" } else { "enabled" }
            );
            assert_eq!(owner.events.len(), usize::from(changed));
            assert_eq!(owner.publications.len(), usize::from(changed));
            if changed {
                assert_eq!(
                    owner.publications[0][if disabling { "disabled" } else { "enabled" }],
                    json!(["exa"])
                )
            }
            assert_eq!(fs::read(&file).ok(), before);
        }
        _ => {
            let on = mode != "off";
            assert_eq!(marker.exists(), !on);
            assert_eq!(owner.events, vec![json!([on, on])]);
            assert_eq!(value["auto_apply"], on);
            assert_eq!(
                value["check_hours"],
                if mode == "fresh" { 24.0 } else { 12.0 }
            );
            assert_eq!(
                read_config_doc(&home.0).unwrap()["plugins"]["auto_apply"],
                on
            );
        }
    }
    if mode != "fresh" {
        assert_eq!(read_config_doc(&home.0).unwrap()["untouched"], true)
    }
}
macro_rules! cases{($suite:ident,$($mode:ident),*)=>{mod $suite{ $(#[test]fn $mode(){super::exercise(stringify!($mode),stringify!($suite))})*}}}
cases!(
    settings,
    normal,
    fresh,
    nested,
    unknown,
    secret,
    undeclared,
    wrong_type,
    race,
    broken,
    locked,
    deny,
    profile,
    subject,
    stale,
    retired,
    bad_profile,
    unrelated,
    no_control,
    no_read
);
cases!(
    auto_update,
    normal,
    fresh,
    read,
    off,
    race,
    broken,
    locked,
    deny,
    profile,
    subject,
    stale,
    retired,
    bad_profile,
    unrelated,
    no_control,
    no_read
);
cases!(
    toggle,
    normal,
    disable,
    force,
    unchanged,
    reload,
    running,
    unknown,
    missing_enable,
    withdrawn,
    revoked,
    force_on,
    inventory,
    unversioned,
    dependency,
    revision,
    locked,
    deny,
    profile,
    subject,
    stale,
    retired,
    bad_profile,
    unrelated,
    no_control,
    no_read
);
