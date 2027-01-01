#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/profile_creation.rs"]
pub mod support;
use fixture::{json, Value};
use support::*;

use client::{actor, Handler};
fn args() -> Value {
    json!({"name":"bot"})
}
fn refused(mut panel: Panel, p: Value, code: i32) {
    let frame = panel.send(p);
    assert_eq!(frame["error"]["code"], code, "{frame}");
    assert!(panel.backend.created.is_empty());
    assert_eq!(panel.backend.aliases, 0);
    assert!(!frame.to_string().contains("SECRET"));
}
#[test]
fn unmounted() {
    let mut a = panel();
    let r = client::rpc(
        &mut client::link(),
        &mut a.app.host,
        "profiles.create",
        args(),
    );
    assert_eq!(r["error"]["code"], -32601);
}
#[test]
fn requires_all_permissions() {
    for caps in [
        ["read", "control"],
        ["read", "create"],
        ["control", "create"],
    ] {
        let mut a = panel();
        assert_eq!(
            a.mount().create_profile(&actor(&caps), &args()),
            Err(CreateFailure::Denied)
        );
        assert_eq!(a.backend.reads.get(), 0);
    }
}
#[test]
fn wrong_profile() {
    refused(panel(), json!({"name":"bot","profile":"else"}), 4001);
}
#[test]
fn missing_name() {
    refused(panel(), json!({"name":"  "}), 4061);
}
#[test]
fn invalid_names() {
    for name in ["Default", "sudo", "ROOT", "../bot", "a/b", "a.b", "-a"] {
        refused(panel(), json!({"name":name}), 4062);
    }
}
#[test]
fn source_rejected() {
    for name in ["bot", "BoT", "../main"] {
        refused(panel(), json!({"name":"bot","clone_from":name}), 4062);
    }
}
#[test]
fn credentials() {
    for key in ["share_auth", "mirror_credentials"] {
        for v in [json!(true), json!("yes")] {
            refused(panel(), json!({"name":"bot",(key):v}), 4062);
        }
    }
}
#[test]
fn malformed() {
    for p in [
        json!({"name":"bot","path":"else"}),
        json!({"name":"bot","soul":1}),
        json!({"name":"bot","report":[]}),
    ] {
        let mut a = panel();
        assert_eq!(
            a.mount()
                .create_profile(&actor(&["read", "create", "control"]), &p),
            Err(CreateFailure::Invalid)
        );
    }
}
#[test]
fn nul() {
    for key in ["soul", "description"] {
        refused(panel(), json!({"name":"bot",(key):"a\0b"}), 4062);
    }
}
#[test]
fn private_source() {
    let mut a = panel();
    let r = a.send(json!({"name":"bot","clone_from":"private"}));
    assert_eq!(r["error"]["code"], 4001);
    assert_eq!(a.backend.reads.get(), 0);
}
#[test]
fn scope_checks() {
    for i in 0..5 {
        let mut a = panel();
        let b = &mut a.backend;
        match i {
            0 => b.scope.subject = "other".into(),
            1 => b.scope.profile = "other".into(),
            2 => b.scope.local = false,
            3 => b.scope.root = "relative".into(),
            _ => b.allowed = false,
        };
        assert_eq!(a.send(args())["error"]["code"], 4001);
        assert_eq!(a.backend.reads.get(), 0);
    }
}
#[test]
fn wrong_snapshot() {
    let mut a = panel();
    a.backend.mismatch = true;
    refused(a, args(), 4064);
}
#[test]
fn missing_snapshot() {
    let mut a = panel();
    a.backend.missing = true;
    refused(a, args(), 4062);
}
#[test]
fn revoked_after_read() {
    let mut a = panel();
    a.backend.revoke_read = true;
    refused(a, args(), 4001);
}
#[test]
fn revoked_before_publish() {
    let mut a = panel();
    a.backend.revoke_model = true;
    refused(
        a,
        json!({"name":"bot","model":"x","provider":"anthropic"}),
        4001,
    );
}
#[test]
fn revoked_after_publish() {
    let mut a = panel();
    a.backend.revoke_publish = true;
    assert_eq!(a.send(args())["error"]["code"], 5062);
    assert!(a.path().is_dir());
    assert_eq!(a.backend.aliases, 0);
}
#[test]
fn collision() {
    let mut a = panel();
    fs::write(a.path(), "existing").unwrap();
    let r = a.send(args());
    assert_eq!(r["error"]["data"]["type"], "FileExistsError");
    assert_eq!(fs::read_to_string(a.path()).unwrap(), "existing");
    assert_eq!(a.backend.aliases, 0);
}
#[test]
fn fresh() {
    let mut a = panel();
    let r = a.send(json!({"name":" bot ","description":" label ","soul":"memo\n"}));
    assert_eq!(r["result"]["ok"], true, "{r}");
    assert_eq!(r["result"]["soul_written"], true);
    assert!(r["result"].get("receipt").is_none());
    assert_eq!(
        fs::read_to_string(a.path().join("SOUL.md")).unwrap(),
        "memo\n"
    );
    let plan = &a.backend.created[0];
    assert_eq!(plan["description"], "label");
    assert!(plan["source"].is_null());
    assert!(!plan.to_string().contains("SECRET"));
    assert_eq!(a.backend.aliases, 1);
}
#[test]
fn clone_options() {
    let mut a = panel();
    a.backend.channels.push("chat".into());
    let r=a.send(json!({"name":"bot","clone_from":"base","report":"true","no_alias":true,"no_skills":"yes","sync_imports":"1"}));
    let receipt = &r["result"]["receipt"];
    assert_eq!(receipt["source_label"], "base", "{r}");
    assert_eq!(receipt["launch_label"], "work");
    assert_eq!(receipt["channels_left_behind"], json!(["chat"]));
    assert_eq!(a.backend.aliases, 0);
    let plan = &a.backend.created[0];
    for k in ["clone_config", "no_skills", "sync_imports"] {
        assert_eq!(plan[k], true);
    }
    for k in ["share_auth", "mirror_credentials", "clone_all"] {
        assert_eq!(plan[k], false);
    }
}
#[test]
fn clone_all() {
    let mut a = panel();
    a.send(json!({"name":"bot","clone_all":true,"clone_channels":true}));
    let p = &a.backend.created[0];
    assert_eq!(p["source"], "work");
    assert_eq!(p["public_channel_settings_only"], true);
    assert_eq!(p["clone_all"], true);
}
#[test]
fn exclusive_channel() {
    let mut a = panel();
    a.backend.served = vec!["work".into(), "other".into()];
    a.backend.channels.push("unknown".into());
    refused(
        a,
        json!({"name":"bot","clone_config":true,"clone_channels":true}),
        4062,
    );
}
#[test]
fn channel_requires_source() {
    refused(panel(), json!({"name":"bot","clone_channels":true}), 4062);
}
#[test]
fn invalid_channel() {
    let mut a = panel();
    a.backend.channels.push("SECRET/token".into());
    refused(a, args(), 4064);
}
#[test]
fn model_override() {
    let mut a = panel();
    let r = a.send(json!({"name":"bot","provider":"ANTHROPIC","model":"custom"}));
    assert_eq!(r["result"]["model_set"], true, "{r}");
    assert_eq!(a.backend.created[0]["config"]["model"]["default"], "custom");
}
#[test]
fn absent_model() {
    let mut a = panel();
    a.backend.model = false;
    refused(
        a,
        json!({"name":"bot","provider":"anthropic","model":"x"}),
        4062,
    );
}
#[test]
fn inherited_model_optional() {
    let mut a = panel();
    a.backend.model = false;
    assert_eq!(
        a.send(args())["result"]["mirrored"]["model_inherited"],
        false
    );
    assert_eq!(a.backend.created[0]["config"], json!({}));
}
#[test]
fn alias_warning() {
    let mut a = panel();
    a.backend.alias_error = true;
    let r = a.send(args());
    assert_eq!(r["result"]["warnings"], json!(["alias wrapper failed"]));
    assert!(!r.to_string().contains("SECRET"));
}
