#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/desktop_publication.rs"]
pub mod data;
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
        desktop_plugin_install::DesktopPublisher,
        plugin_catalog_presence::{Catalog, Manifests},
        plugins_admission::{AdmissionRefused, Publisher, Selection},
    },
    tools::registry::Names,
    tui_gateway::methods_tools::{
        InstalledPlugins, PluginMaintenance, PluginOwner, WithPluginPreferences,
    },
};
use client::{link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Host};
use fixture::{json, Value};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
};
const METHOD: &str = "plugins.manage";

use std::fs;
struct Owner<'a> {
    backend: DesktopPublisher<'a>,
    revoked: &'a Cell<bool>,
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
    fn publish_explicit(&mut self, _: &Value) -> Result<(), AdmissionRefused> {
        panic!()
    }
}
impl PluginOwner for Owner<'_> {
    fn maintenance(&mut self) -> Option<&mut dyn PluginMaintenance> {
        Some(&mut self.backend)
    }
    fn generation(&self, _: &AuthorityConnection) -> ControlResult<u64> {
        if self.revoked.get() {
            return Err(AuthorityRefusal::new("runtime_retired"));
        }
        Ok(5)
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

fn exercise(mode: &str, paired: bool) {
    let f = data::Fixture::new(paired);
    let mut host = Host::default();
    let mut plugins = InstalledPlugins::default();
    let name = if paired { "exa" } else { "search" };
    let target = f.root.join(name);
    if matches!(mode, "force" | "exists" | "target") {
        fs::create_dir(&target).unwrap();
        fs::write(target.join("plugin.js"), "previous").unwrap();
    }
    let revoked = Cell::new(false);
    let approvals = Cell::new(0);
    let mut approve = |plan: &Value| {
        approvals.set(approvals.get() + 1);
        assert_eq!(plan["name"], name);
        if plan["action"] == "install_desktop" {
            match mode {
                "target" => fs::write(target.join("plugin.js"), "external").unwrap(),
                "source" => fs::write(
                    f.package.join(if paired {
                        "desktop/plugin.js"
                    } else {
                        "plugin.js"
                    }),
                    "changed",
                )
                .unwrap(),
                "revoked" => revoked.set(true),
                "new_folder" => fs::create_dir(&target).unwrap(),
                _ => {}
            }
        }
        !(mode == "denied" || (mode == "keep" && plan["action"] == "remove_desktop"))
    };
    let mut owner = Owner {
        backend: f.publisher(&mut approve),
        revoked: &revoked,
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
        home: &f.package,
        profile: "work",
        subject: "owner",
        locked: &[],
        installed: &mut plugins,
        removed: &[],
        catalog: Catalog {
            entries: &f.pin,
            manifests: &Manifests::default(),
            facts: &facts,
            context: &LookupContext::default(),
            host: &Local,
            interactive: false,
            allow_probe: &|_, _| panic!(),
        },
    };
    let mut t = link();
    let inspect = rpc(
        &mut t,
        &mut mount,
        METHOD,
        json!({"action":"inspect","catalog_name":"exa"}),
    );
    let report = &inspect["result"];
    assert_eq!(report["desktop"], true, "{inspect}");
    assert_eq!(report["agent"], paired);
    assert_eq!(approvals.get(), 0);
    let mut request = json!({"action":"install_desktop","catalog_name":"exa","ref":report["sha"],
        "force":matches!(mode,"force"|"target")});
    if mode == "wrong_ref" {
        request["ref"] = json!("c".repeat(40))
    }
    if mode == "bad_path" {
        request["repo"] = json!("https://other.example.org/evil");
        request["catalog_name"] = Value::Null;
    }
    let r = rpc(&mut t, &mut mount, METHOD, request);
    if !matches!(mode, "normal" | "force" | "keep") {
        assert!(r.get("error").is_some(), "{mode}: {r}");
        match mode {
            "exists" => {
                assert_eq!(r["error"]["data"]["reason"], "exists");
                assert_eq!(fs::read(target.join("plugin.js")).unwrap(), b"previous");
            }
            "target" => assert_eq!(fs::read(target.join("plugin.js")).unwrap(), b"external"),
            "new_folder" => assert_eq!(target.read_dir().unwrap().count(), 0),
            _ => assert!(!target.exists(), "{mode}"),
        }
        assert_eq!(
            approvals.get(),
            usize::from(!matches!(mode, "exists" | "bad_path" | "wrong_ref"))
        );
        return;
    }
    assert_eq!(r["result"]["paired_with_agent"], paired, "{r}");
    assert_eq!(r["result"]["plugin_name"], name);
    assert_eq!(fs::read(target.join("plugin.js")).unwrap(), b"new");
    assert_eq!(approvals.get(), 1);
    let mut remove = json!({"action":"remove_desktop","name":name});
    if paired {
        let refuse = rpc(&mut t, &mut mount, METHOD, remove.clone());
        assert_eq!(refuse["error"]["data"]["reason"], "paired_desktop");
        assert_eq!(approvals.get(), 1);
        assert!(target.is_dir());
        remove["force"] = json!(true);
    }
    let r = rpc(&mut t, &mut mount, METHOD, remove);
    assert_eq!(approvals.get(), 2);
    assert_eq!(target.is_dir(), mode == "keep");
    if mode == "keep" {
        assert!(r.get("error").is_some())
    } else {
        assert_eq!(r["result"]["ok"], true);
        assert_eq!(r["result"]["unpaired_from"].is_string(), paired);
        assert_eq!(f.root.read_dir().unwrap().count(), 0)
    }
}
macro_rules! scenarios {($($mode:ident),*)=>{$(mod $mode {
    #[test]fn standalone(){super::exercise(stringify!($mode),false)}
    #[test]fn package(){super::exercise(stringify!($mode),true)}
})*}}
scenarios!(
    normal, force, keep, revoked, source, target, new_folder, wrong_ref, bad_path, denied, exists
);
