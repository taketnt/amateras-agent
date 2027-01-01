#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
use amateras_agent::{
    amateras_platform::{
        host::facts::Facts,
        resolver::{app::Local, core::LookupContext},
    },
    hermes_cli::plugin_catalog_presence::{Catalog, Manifests},
    tui_gateway::{
        methods_tools::{InstalledPlugins, WithPlugins},
        methods_tools_plugin_servers::{Loaded, Server},
    },
};
use client::{actor, link, rpc, AuthorityConnection, Handler, Host};
use fixture::{json, Value};
use std::cell::Cell;
const MANAGE: &str = "plugins.manage";
const LEGACY: &str = "plugins.list";
const LOOKUP: &str = "plugins.catalog.lookup";
const ID: &str = "platform/slack";
fn pin(name: &str) -> Value {
    json!({"name":name,"repo":format!("https://github.com/example/{name}"),"sha":"a".repeat(40),
        "title":format!("App {name}"),"version":"1.2","tier":"official","default":true,
        "description":"First. More. Disclosure: Local only. Extra.","onboarding":true})
}
fn installed() -> InstalledPlugins {
    let mut p = InstalledPlugins {
        entries: vec![
            json!({"name":"slack","key":ID,"version":"1","source":"git","install_dir":"plugins/chat","portable":true,
            "has_desktop_half":true,"description":"Slack client",
            "manifest":{"tools":["PRIVATE"],"extensions":{"com.nousresearch.hermes":{"servers":{"app":{}}}},
            "config_schema":{"token":{"type":"secret","default":"PRIVATE","env":"TOKEN"},
            "room":{"type":"string","default":"general"},"security.secret":{"default":"PRIVATE"}}}}),
            json!({"name":"slack","key":"other/slack","source":"bundled","portable":false}),
            json!({"name":"line","source":"project","manifest_error":"PRIVATE"}),
            json!({"name":"not-admitted","key":"PRIVATE","source":"git"}),
            json!({"name":"exa","source":"PRIVATE"}),
        ],
        ..Default::default()
    };
    p.selection.enabled = [ID.into(), "line".into()].into();
    p.runtime.loaded.insert(
        ID.into(),
        Loaded {
            version: Some("1".into()),
            registered: ["open_room".into(), "terminal".into()].into(),
            ..Default::default()
        },
    );
    p.runtime.loaded.insert(
        "line".into(),
        Loaded {
            disabled: true,
            ..Default::default()
        },
    );
    p.runtime.loaded.insert("PRIVATE".into(), Loaded::default());
    p.runtime.servers.insert(
        "app".into(),
        Server {
            owner: ID.into(),
            connected: true,
            cached: ["fetch".into()].into(),
            ..Default::default()
        },
    );
    p.present_secrets.insert(ID.into(), ["TOKEN".into()].into());
    p.settings.insert(
        ID.into(),
        json!({"token":"PRIVATE","room":"current","other":"PRIVATE"}),
    );
    p.installs.insert(ID.into(),json!({"repo":"https://github.com/example/slack.git","sha":"b".repeat(40),
        "pinned_sha":"c".repeat(40),"installed_source":"git","update_target":"next","extra":"PRIVATE"}));
    p
}
struct Layer<'a>(&'a dyn Handler);
impl Handler for Layer<'_> {
    fn downstream(&self) -> Option<&dyn Handler> {
        Some(self.0)
    }
    fn owns(&self, _: &AuthorityConnection, _: &str) -> bool {
        false
    }
}
fn run(mode: &str, method: &str, mut params: Value) -> Value {
    let mut host = Host::default();
    let mut plugins = installed();
    let mut entries = vec![pin("slack"), pin("line"), pin("exa"), pin("kanban")];
    entries[1]["platforms"] = json!(["windows"]);
    entries[2]["platforms"] = json!(["macos"]);
    if mode == "empty" {
        entries.clear()
    }
    if mode == "duplicate" {
        entries.push(pin("slack"))
    }
    if mode == "shadow" {
        plugins
            .entries
            .push(json!({"name":"slack","key":"slack","source":"user"}));
        plugins.selection.disabled.insert("slack".into());
    }
    if mode == "bundled" || mode == "portable" {
        plugins.entries[1]["manifest"] = json!({"kind":"platform"});
        plugins.entries[1]["install_dir"] = json!("bundled/slack");
        plugins.entries[1]["portable"] = json!(mode == "portable");
    }
    if mode == "other_source" {
        plugins.installs.get_mut(ID).unwrap()["subdir"] = json!("other")
    }
    if mode == "duplicate_key" {
        plugins.entries.push(plugins.entries[0].clone())
    }
    if mode == "disabled" {
        plugins.selection.disabled.insert(ID.into());
    }
    let mut removed = vec![json!({"name":"kanban"})];
    if mode == "withdrawn" {
        removed.push(json!({"repo":"https://github.com/example/slack.git"}))
    }
    let facts = Facts {
        os_family: "darwin".into(),
        native_arch: "arm64".into(),
        cpu_model: String::new(),
        cpu_vendor: String::new(),
        ram_total_bytes: None,
        gpu_class: String::new(),
        nvidia_gpus: vec![],
    };
    let calls = Cell::new(0);
    let check = || {
        calls.set(calls.get() + 1);
        mode != "stale" && (mode != "revoked" || calls.get() < 2)
    };
    let mount = WithPlugins {
        host: &mut host,
        profile: if mode == "profile" { "other" } else { "work" },
        subject: if mode == "subject" {
            "someone"
        } else {
            "owner"
        },
        current: &check,
        installed: &plugins,
        removed: &removed,
        catalog: Catalog {
            entries: &entries,
            manifests: &Manifests::default(),
            facts: &facts,
            context: &LookupContext::default(),
            host: &Local,
            interactive: false,
            allow_probe: &|_, _| panic!("unexpected probe"),
        },
    };
    let mut layer = Layer(&mount);
    let mut a = actor(if mode == "no_read" { &[] } else { &["read"] });
    if mode == "closed" {
        a.close()
    }
    let direct = |p: &Value| layer.plugin_query(&a, method, p);
    match mode {
        "readonly" => return direct(&params).unwrap(),
        "closed" | "no_read" => {
            assert!(direct(&params).is_err());
            assert_eq!(calls.get(), 0);
            return Value::Null;
        }
        "unmounted" => {
            assert!(Host::default().plugin_query(&a, method, &params).is_err());
            return Value::Null;
        }
        "extra" => params["session_id"] = json!("other"),
        "mismatch" => params["profile"] = json!("other"),
        _ => {}
    }
    let r = rpc(&mut link(), &mut layer, method, params);
    assert!(!r.to_string().contains("PRIVATE"), "{r}");
    if matches!(
        mode,
        "extra" | "profile" | "subject" | "stale" | "revoked" | "mismatch" | "reject"
    ) {
        assert!(r.get("error").is_some(), "{r}");
        if mode == "revoked" {
            assert_eq!(calls.get(), 2)
        }
        return Value::Null;
    }
    assert!(r.get("result").is_some(), "{r}");
    assert_eq!(calls.get(), 2);
    r["result"].clone()
}

fn presence() -> Value {
    json!({"action":"presence","names":["exa","kanban","line","slack","exa","missing"]})
}
fn lookup() -> Value {
    json!({"name":"slack","profile":"work"})
}
fn onboarding() -> Value {
    json!({"action":"onboarding"})
}
fn verify(mode: &str, m: &str, p: Value) {
    let value = run(mode, m, p.clone());
    if mode == "readonly" {
        assert_eq!(value, run("wire", m, p))
    }
}
macro_rules! access { ($($case:ident),*)=>{$(mod $case {
    use super::*;
    #[test] fn catalog(){verify(stringify!($case),LOOKUP,lookup())}
    #[test] fn list(){verify(stringify!($case),MANAGE,json!({"action":"list"}))}
    #[test] fn legacy(){verify(stringify!($case),LEGACY,json!({}))}
    #[test] fn welcome(){verify(stringify!($case),MANAGE,onboarding())}
    #[test] fn status(){verify(stringify!($case),MANAGE,presence())}
})*}}
access!(readonly, closed, no_read, unmounted, extra, mismatch, profile, subject, stale, revoked);
#[test]
fn listing() {
    let value = run("wire", MANAGE, json!({}));
    assert_eq!(
        value,
        run("wire", MANAGE, json!({"action":"list","profile":"work"}))
    );
    assert_eq!(value["user_count"], 2);
    assert_eq!(value["bundled_count"], 1);
    let rows = value["plugins"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["key"], "line");
    assert_eq!(rows[0]["status"], "enabled");
    assert_eq!(rows[1]["key"], "other/slack");
    assert_eq!(rows[1]["status"], "not enabled");
    for field in ["tools", "settings_schema", "servers"] {
        assert_eq!(rows[1][field], json!([]))
    }
    let row = &rows[2];
    assert_eq!(row["status"], "enabled");
    assert_eq!(row["tools"], json!(["fetch", "open_room"]));
    assert_eq!(
        row["servers"],
        json!([{"name":"app","state":"connected","sentence":""}])
    );
    assert_eq!(row["has_desktop_half"], true);
    assert_eq!(row["portable"], true);
    assert_eq!(row["settings_schema"][0]["value"], "current");
    let token = &row["settings_schema"][1];
    assert_eq!(token["env"], "TOKEN");
    assert_eq!(token["has_value"], true);
    assert!(token.get("value").is_none() && token.get("default").is_none());
    assert_eq!(row["catalog_default"], true);
    assert_eq!(row["catalog_version"], "1.2");
    assert_eq!(row["catalog_name"], "slack");
    assert_eq!(row["catalog_tier"], "official");
    assert_eq!(row["catalog_sha"], "a".repeat(40));
    assert_eq!(row["installed_sha"], "b".repeat(40));
    assert_eq!(row["pinned_sha"], "c".repeat(40));
    assert_eq!(row["update_available"], true);
    assert_eq!(row["update_target"], "next");
    assert_eq!(
        run("disabled", MANAGE, json!({}))["plugins"][2]["status"],
        "disabled"
    );
    assert_eq!(run("duplicate_key", MANAGE, json!({}))["user_count"], 1);
}
#[test]
fn exact_keys_and_default_activation() {
    let rows = run("shadow", MANAGE, json!({}));
    for (key, expected) in [
        ("other/slack", "not enabled"),
        (ID, "enabled"),
        ("slack", "disabled"),
    ] {
        let row = rows["plugins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["key"] == key)
            .unwrap();
        assert_eq!(row["status"], expected, "{key}");
    }
    assert_eq!(
        run("bundled", MANAGE, json!({}))["plugins"][1]["status"],
        "enabled"
    );
    assert_eq!(
        run("portable", MANAGE, json!({}))["plugins"][1]["status"],
        "not enabled"
    );
}
#[test]
fn loaded_only() {
    assert_eq!(
        run("wire", LEGACY, json!({})),
        json!({"plugins":[
            {"name":"line","version":"?","enabled":false},{"name":ID,"version":"1","enabled":true}
        ]})
    );
}
#[test]
fn catalog_order_platform_and_disclosure() {
    let result = run("wire", MANAGE, presence());
    let rows = result["presence"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        json!({"name":"exa","title":"App exa","state":"unknown","sentence":"","disclosure":"Local only."})
    );
    assert_eq!(rows[1]["name"], "slack");
    let welcome = run("wire", MANAGE, onboarding());
    let rows = welcome["onboarding"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["name"], "slack");
    assert_eq!(rows[0]["description"], "First.");
    assert_eq!(rows[1]["name"], "exa");
    assert_eq!(run("wire", LOOKUP, lookup())["status"], "found");
    assert_eq!(
        run("wire", LOOKUP, json!({"name":"line"}))["status"],
        "found"
    );
    assert_eq!(
        run("wire", LOOKUP, json!({"name":"../slack"}))["status"],
        "invalid_name"
    );
    assert_eq!(
        run("wire", MANAGE, json!({"action":"presence"})),
        json!({"presence":[]})
    );
}
#[test]
fn same_catalog_across_views() {
    for mode in ["duplicate", "withdrawn", "empty", "other_source"] {
        let result = run(mode, MANAGE, json!({}));
        let row = &result["plugins"][2];
        assert_eq!(row["catalog_default"], false);
        assert!(row.get("catalog_name").is_none());
        assert_eq!(row["installed_sha"], "b".repeat(40));
        if mode == "other_source" {
            continue;
        }
        assert_eq!(
            run(mode, LOOKUP, lookup())["status"],
            if mode == "empty" {
                "unavailable"
            } else {
                "unknown"
            }
        );
        for p in [onboarding(), presence()] {
            let v = run(mode, MANAGE, p);
            assert!(!v.to_string().contains("slack"))
        }
    }
}
#[test]
fn changes_never_go_to_the_read_handler() {
    for action in [
        "install",
        "toggle",
        "update",
        "remove",
        "update_all",
        "check",
        "settings",
        "auto_update",
        "inspect",
        "remove_desktop",
        "install_desktop",
    ] {
        run("reject", MANAGE, json!({"action":action}));
    }
    for params in [
        json!({"action":"presence","names":[1]}),
        json!({"action":"list","enable":true}),
        json!({"action":"onboarding","key":"slack"}),
    ] {
        run("reject", MANAGE, params);
    }
}
