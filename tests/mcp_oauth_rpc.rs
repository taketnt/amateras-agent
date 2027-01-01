#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/mcp_sign_in.rs"]
pub mod sign_in;
#[path = "transfer/gateway_mcp.rs"]
pub mod support;
use fixture::json;
use sign_in::*;

use amateras_agent::tui_gateway::methods_tools::WithMcpServers;
use client::{actor, AuthorityConnection, Handler, Host};

#[test]
fn relay_to_approval() {
    let (mut h, counts) = setup("escaped");
    h.user["mcp_servers"]["demo"]["tools"] = json!({"exclude":["skip"]});
    let started = h.ok(START, start());
    assert_eq!(started["flow"], "pkce");
    assert_eq!(started["ok"], true);
    let pending = h.ok(POLL, session());
    assert_eq!(pending["auth_url"], started["auth_url"]);
    assert_eq!(pending["status"], "pending");
    assert_eq!(
        h.ok(CALLBACK, callback()),
        json!({"ok":true,"session_id":ID})
    );
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
    let approved = h.ok(POLL, session());
    assert_eq!(approved["status"], "approved");
    assert_eq!(
        approved["tools"],
        json!([{"name":"visible","description":""}])
    );
    assert!(approved["auth_url"].is_null());
    assert_eq!(h.ok(POLL, session()), approved);
    assert_eq!(h.ok(CANCEL, session())["status"], "approved");
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
    assert_eq!(h.sessions.as_ref().unwrap().pending(), 0);
    let counts = counts.lock().unwrap();
    assert_eq!(
        (
            counts.starts,
            counts.listeners,
            counts.exchanges,
            counts.commits,
            counts.closed
        ),
        (1, 0, 1, 1, 1)
    );
}
#[test]
fn plugin_attempt_does_not_become_user_config() {
    let (mut h, counts) = setup("");
    h.plugin = true;
    h.mode = "locked";
    let before = h.user.clone();
    h.ok(
        START,
        json!({"name":"portable","client_redirect_uri":REDIRECT}),
    );
    let mut cb = callback();
    cb["name"] = json!("portable");
    assert_eq!(h.ok(CALLBACK, cb)["ok"], true);
    assert_eq!(
        h.ok(POLL, json!({"name":"portable","session_id":ID}))["status"],
        "approved"
    );
    assert_eq!(counts.lock().unwrap().plugin.as_deref(), Some("extension"));
    assert_eq!(h.user, before);
}
#[test]
fn listener_receives_callback_without_relay() {
    let (mut h, counts) = setup("listener");
    h.ok(START, json!({"name":"demo"}));
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
    assert_eq!(h.ok(POLL, session())["status"], "pending");
    assert_eq!(h.ok(POLL, session())["status"], "approved");
    let r = counts.lock().unwrap();
    assert_eq!((r.listeners, r.commits, r.closed), (1, 1, 1));
}
#[test]
fn callback_errors_do_not_consume_valid_state() {
    let (mut h, counts) = opened("");
    for (key, value) in [
        ("state", "wrong"),
        ("iss", "https://other.example"),
        ("iss", ""),
        ("code", ""),
        ("code", "x\ny"),
        ("error", "denied"),
    ] {
        let mut cb = callback();
        cb[key] = json!(value);
        assert_eq!(h.ok(CALLBACK, cb)["ok"], false);
    }
    assert_eq!(counts.lock().unwrap().exchanges, 0);
    assert_eq!(h.ok(CALLBACK, callback())["ok"], true);
    assert_eq!(h.ok(POLL, session())["status"], "approved");
}
#[test]
fn issuer_omission_requires_explicit_support() {
    let (mut h, _) = opened("optional");
    let mut cb = callback();
    cb["iss"] = json!("https://other.example");
    assert_eq!(h.ok(CALLBACK, cb.clone())["ok"], false);
    cb.as_object_mut().unwrap().remove("iss");
    assert_eq!(h.ok(CALLBACK, cb)["ok"], true);
}
#[test]
fn user_denial_is_terminal() {
    let (mut h, counts) = opened("");
    let mut cb = callback();
    cb["code"] = json!(null);
    cb["error"] = json!("PRIVATE");
    assert_eq!(h.ok(CALLBACK, cb)["ok"], true);
    assert_eq!(h.ok(POLL, session())["status"], "error");
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
    let r = counts.lock().unwrap();
    assert_eq!((r.exchanges, r.commits, r.closed), (0, 0, 1));
}
#[test]
fn profile_and_user_are_both_required() {
    let (mut h, counts) = opened("");
    for (profile, user) in [("other", "owner"), ("work", "other")] {
        let a = AuthorityConnection::new(profile, "inst", &json!({"user_id":user}), false).unwrap();
        let mut host = Host::default();
        let mut layer = WithMcpServers {
            host: &mut host,
            owner: &mut h,
        };
        for (m, p) in [
            (POLL, session()),
            (CALLBACK, callback()),
            (CANCEL, session()),
        ] {
            let result = layer.mcp_request(&a, m, &p).unwrap();
            assert!(result["error_message"].is_string());
            assert!(result["auth_url"].is_null());
        }
    }
    assert_eq!(h.ok(POLL, session())["status"], "pending");
    assert_eq!(counts.lock().unwrap().closed, 0);
}
#[test]
fn unknown_session_does_not_disclose_other_server() {
    let (mut h, _) = opened("");
    h.user["mcp_servers"]["other"] = h.user["mcp_servers"]["demo"].clone();
    let mut wrong = session();
    wrong["name"] = json!("other");
    let unknown = h.ok(POLL, named("absent"));
    assert_eq!(h.ok(POLL, wrong), unknown);
    assert_eq!(h.ok(CANCEL, named("absent"))["ok"], false);
    assert_eq!(h.ok(POLL, session())["status"], "pending");
}
#[test]
fn ownership_generation_change() {
    let (mut h, counts) = opened("");
    h.mode = "new_generation";
    assert_eq!(h.ok(CALLBACK, callback())["ok"], false);
    assert_eq!(h.ok(POLL, session())["status"], "error");
    assert_eq!(counts.lock().unwrap().exchanges, 0);
}
#[test]
fn setting_change_blocks_commit() {
    let (mut h, counts) = opened("");
    h.ok(CALLBACK, callback());
    h.user["mcp_servers"]["demo"]["enabled"] = json!(false);
    assert_eq!(h.ok(POLL, session())["status"], "error");
    assert_eq!(counts.lock().unwrap().commits, 0);
}
#[test]
fn profile_mismatch_at_transport() {
    let (mut h, _) = opened("");
    let mut p = session();
    p["profile"] = json!("other");
    h.error(CANCEL, p, 4001);
    assert_eq!(h.ok(POLL, session())["status"], "pending");
}
#[test]
fn read_permission_alone_is_insufficient() {
    let (mut h, _) = setup("");
    let mut host = Host::default();
    let mut layer = WithMcpServers {
        host: &mut host,
        owner: &mut h,
    };
    for (m, p) in [
        (START, start()),
        (POLL, session()),
        (CALLBACK, callback()),
        (CANCEL, session()),
    ] {
        assert!(layer.mcp_request(&actor(&["read"]), m, &p).is_err());
    }
    assert_eq!(h.reads.get(), 0);
}
#[test]
fn start_requires_authorized_configuration() {
    for mode in ["managed", "locked", "login", "revoked", "get", "changed"] {
        let (mut h, r) = setup("");
        h.mode = mode;
        h.error(START, start(), 4001);
        assert_eq!(r.lock().unwrap().starts, 0);
    }
    let (mut h, _) = setup("");
    h.error(START, json!({"name":"missing"}), 4064);
    h.sessions = None;
    h.error(START, start(), -32601);
}
#[test]
fn incompatible_transport_or_auth() {
    for cfg in [
        json!({"command":"tool"}),
        json!({"url":"http://demo.example/mcp"}),
        json!({"url":support::URL,"command":"tool"}),
        json!({"url":support::URL,"auth":"header"}),
        json!({"url":support::URL,"headers":{"Authorization":"PRIVATE"}}),
        json!({"url":"https://user@demo.example/mcp"}),
    ] {
        let (mut h, r) = setup("");
        h.user["mcp_servers"]["demo"] = cfg;
        h.error(START, start(), 4001);
        assert_eq!(r.lock().unwrap().starts, 0);
    }
}
#[test]
fn rejected_redirect_never_opens_worker() {
    let (mut h, counts) = setup("");
    for redirect in [
        "https://remote.example",
        "http://localhost:0",
        "http://localhost:5/../cb",
        "http://127.0.0.1:1/cb?secret",
        "http://localhost:12@remote.example:2/",
    ] {
        h.error(
            START,
            json!({"name":"demo","client_redirect_uri":redirect}),
            4001,
        );
    }
    assert_eq!(counts.lock().unwrap().starts, 0);
}
