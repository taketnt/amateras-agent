#[path = "transfer/desktop_profiles.rs"]
mod support;
#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::hermes_cli::desktop_plugin_halves::{INSTALL_ORIGIN, PACKAGE_MARKER};
use serde_json::{json, Value};
use std::fs;
use support::*;

use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    web_routers::desktop_plugins::PLUGIN_SOURCE_MAX_BYTES,
    web_server_app::{App, Request},
};
fn owner() -> Principal {
    Principal {
        provider: "local".into(),
        user: "alice".into(),
        profile: None,
        source: Source::Session,
        local_owner: true,
    }
}
fn request(
    f: &Setup,
    op: &str,
    user: Option<&Principal>,
    body: Option<Value>,
) -> Result<Value, u16> {
    let origin = "https://app.example";
    let target = format!("/api/desktop-plugins/{op}");
    let data = body.map(|v| v.to_string()).unwrap_or_default();
    let length = data.len().to_string();
    let post = op == "reconcile" || op == "adopt";
    App::new(origin, "", 65536, "webapp").unwrap().dispatch(
        Request {
            method: if post { "POST" } else { "GET" },
            target: &target,
            host: "app.example",
            origin: Some(origin),
            length: post.then_some(&length),
            content_type: post.then_some("application/json"),
            principal: user,
        },
        data.as_bytes(),
        &f.host,
    )
}
fn call(f: &Setup, op: &str) -> Value {
    request(f, op, Some(&owner()), None).unwrap()
}
fn access(f: &Setup, op: &str, path: &str) -> Result<Value, u16> {
    request(
        f,
        &format!("{op}?path={}/{}", f.app.display(), path),
        Some(&owner()),
        None,
    )
}
fn adopt(f: &Setup, body: Value) -> Result<Value, u16> {
    request(f, "adopt", Some(&owner()), Some(body))
}
#[test]
fn scan_then_switch_and_reconcile() {
    let f = setup();
    f.package("default", "demo", "one");
    f.package("beta", "demo", "two");
    assert_eq!(call(&f, "root"), json!({"root":f.app}));
    assert_eq!(f.read("demo"), "one");
    let list = access(&f, "list", "").unwrap();
    assert_eq!(
        list,
        json!({"entries":[{"name":"demo","path":f.app.join("demo"),"isDirectory":true}]})
    );
    let list = access(&f, "list", "demo").unwrap();
    assert_eq!(list["entries"][0]["name"], PACKAGE_MARKER);
    assert_eq!(list["entries"][1]["isDirectory"], false);
    let selected = adopt(&f, json!({"name":"demo","profile":"beta"})).unwrap();
    assert_eq!(selected["published"], json!([f.app.join("demo")]));
    assert_eq!(call(&f, "reconcile"), json!({"touched":[],"refused":[]}));
    assert_eq!(access(&f, "read", "demo/plugin.js").unwrap()["text"], "two");
    let record = access(&f, "read", &format!("demo/{PACKAGE_MARKER}")).unwrap();
    let marker: Value = serde_json::from_str(record["text"].as_str().unwrap()).unwrap();
    assert_eq!(marker["package"], "demo");
}
#[test]
fn read_reports_bytes_before_decoding() {
    let f = setup();
    fs::create_dir(f.app.join("p")).unwrap();
    fs::write(f.app.join("p/plugin.js"), [239, 187, 191, 65, 255]).unwrap();
    assert_eq!(
        access(&f, "read", "p/plugin.js").unwrap(),
        json!({"path":f.app.join("p/plugin.js"),"text":"A�","byteSize":5,"truncated":false})
    );
    fs::write(f.app.join("p").join(INSTALL_ORIGIN), "{}").unwrap();
    assert_eq!(
        access(&f, "read", &format!("p/{INSTALL_ORIGIN}")).unwrap()["text"],
        "{}"
    );
}
#[test]
fn read_limit_is_not_truncation() {
    let f = setup();
    fs::create_dir(f.app.join("p")).unwrap();
    fs::File::create(f.app.join("p/plugin.js"))
        .unwrap()
        .set_len(PLUGIN_SOURCE_MAX_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(access(&f, "read", "p/plugin.js"), Err(413));
}
#[test]
fn auth_before_scan() {
    let f = setup();
    f.package("default", "demo", "one");
    assert!(request(&f, "root", None, None).is_err());
    for p in [
        Principal {
            local_owner: false,
            ..owner()
        },
        Principal {
            profile: Some("default".into()),
            ..owner()
        },
        Principal {
            source: Source::Peer,
            ..owner()
        },
    ] {
        for op in ["root", "reconcile", "list?path=/", "read?path=/"] {
            assert!(request(&f, op, Some(&p), None).is_err());
        }
        assert!(request(
            &f,
            "adopt",
            Some(&p),
            Some(json!({"profile":"default","name":"demo"}))
        )
        .is_err());
    }
    assert!(request(&f, "root?profile=beta", Some(&owner()), None).is_err());
    assert!(!f.app.join("demo").exists());
}
#[test]
fn bad_selection() {
    let f = setup();
    f.package("default", "demo", "one");
    for body in [
        json!({"profile":"default","name":"../demo"}),
        json!({"profile":"missing","name":"demo"}),
        json!({"profile":"default","name":"other"}),
    ] {
        assert_eq!(adopt(&f, body), Err(404));
    }
    assert_eq!(adopt(&f, json!({"profile":"default"})), Err(422));
    assert!(!f.app.join("demo").exists());
}
#[test]
fn refused_package_report_and_manual_error() {
    let f = setup();
    let p = f.package("default", "bad", "one");
    fs::write(p.join(INSTALL_ORIGIN), "{}").unwrap();
    assert_eq!(call(&f, "reconcile")["refused"][0]["name"], "bad");
    assert_eq!(
        adopt(&f, json!({"profile":"default","name":"bad"})),
        Err(422)
    );
}
#[test]
fn only_loader_files_are_readable() {
    let f = setup();
    f.package("default", "demo", "one");
    call(&f, "root");
    fs::create_dir(f.app.join("demo/sub")).unwrap();
    fs::write(f.app.join("demo/sub/plugin.js"), "no").unwrap();
    fs::write(f.app.join("demo/secret"), "no").unwrap();
    fs::write(f.app.join("plugin.js"), "no").unwrap();
    for path in [
        "demo/secret",
        "demo/sub/plugin.js",
        "plugin.js",
        "demo",
        "demo/../demo/plugin.js",
        "../plugins/demo/plugin.js",
        "demo/.env",
        "demo/PLUGIN.JS",
    ] {
        assert!(access(&f, "read", path).is_err(), "{path}");
    }
    for path in ["demo/sub", "demo/plugin.js", "../plugins", "missing"] {
        assert!(access(&f, "list", path).is_err());
    }
    assert!(request(&f, "list?path=/", Some(&owner()), None).is_err());
}
#[cfg(unix)]
#[test]
fn refuse_linked_files_and_folders() {
    use std::os::unix::fs::symlink;
    let f = setup();
    let p = f.package("default", "demo", "one");
    symlink(&p, f.app.join("linked")).unwrap();
    assert_eq!(access(&f, "read", "linked/plugin.js"), Err(404));
    assert_eq!(access(&f, "list", "linked"), Err(404));
    fs::create_dir(f.app.join("p")).unwrap();
    symlink(p.join("plugin.js"), f.app.join("p/plugin.js")).unwrap();
    assert_eq!(access(&f, "read", "p/plugin.js"), Err(404));
    fs::hard_link(p.join("plugin.js"), f.app.join("p").join(PACKAGE_MARKER)).unwrap();
    assert_eq!(access(&f, "read", &format!("p/{PACKAGE_MARKER}")), Err(404));
}
