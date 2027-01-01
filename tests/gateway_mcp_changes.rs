#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/gateway_mcp.rs"]
pub mod support;
use amateras_agent::tui_gateway::methods_tools::WithMcpServers;
use client::{actor, Handler, Host};
use fixture::{json, Value};
use support::*;

const ADD: &str = "mcp.servers.add";
const KEY: &str = "mcp.servers.set_api_key";
const REMOVE: &str = "mcp.servers.remove";
fn add() -> Value {
    json!({"name":"new","config":{"url":URL,"tools":{"include":["foo"]}}})
}
fn key() -> Value {
    json!({"name":"demo","value":"bEaReR PRIVATE"})
}
fn remove() -> Value {
    json!({"name":"demo"})
}

#[test]
fn http_add_then_remove() {
    let mut h = Owner::new();
    let before = h.user.clone();
    let r = h.ok(ADD, add());
    assert_eq!(r["name"], "new");
    assert_eq!(r["server"]["transport"], "http");
    assert_eq!(r["server"]["enabled"], false);
    assert_eq!(r["server"]["tools"]["include"], json!(["foo"]));
    assert_eq!(h.user["other"], "preserved");
    let removed = h.ok(REMOVE, json!({"name":"new"}));
    assert_eq!(removed, json!({"ok":true,"removed":true}));
    assert_eq!(h.user, before);
    assert_eq!(h.writes, 2);
    assert_eq!(h.probes, 0);
}

#[test]
fn explicit_transport_ignores_stale_preset() {
    let mut h = Owner::new();
    let r=h.ok(ADD,json!({"name":"new","preset":"gone","config":{"command":"local","args":["--version"],"env":{"TOKEN":"${MCP_KEY}"}}}));
    assert_eq!(r["server"]["transport"], "stdio");
    assert_eq!(r["server"]["args"], json!(["--version"]));
    assert_eq!(r["server"]["env"], json!(["TOKEN"]));
    assert_eq!(h.user["mcp_servers"]["new"]["env"]["TOKEN"], "${MCP_KEY}");
}

#[test]
fn approved_preset_overrides() {
    let mut h = Owner::new();
    let r = h.ok(
        ADD,
        json!({"name":"new","preset":"demo","config":{"timeout":12}}),
    );
    assert_eq!(r["server"]["url"], URL);
    assert_eq!(h.user["mcp_servers"]["new"]["timeout"], 12);
}

#[test]
fn bearer_is_saved_as_a_reference() {
    let mut h = Owner::new();
    h.user = json!({});
    let mut params = add();
    params["bearer_token"] = json!("Bearer PRIVATE");
    let r = h.ok(ADD, params);
    assert_eq!(h.writes, 1);
    assert_eq!(r["server"]["auth"], "header");
    assert_eq!(h.secret, Some(("MCP_NEW_API_KEY".into(), "PRIVATE".into())));
    assert_eq!(
        h.user["mcp_servers"]["new"]["headers"]["Authorization"],
        "Bearer ${MCP_NEW_API_KEY}"
    );
}

#[test]
fn reuse_requires_destination_approval() {
    let mut h = Owner::new();
    let mut params = add();
    params["config"]["auth"] = json!("header");
    h.error(ADD, params.clone(), 4063);
    h.mode = "local";
    let r = h.ok(ADD, params);
    assert_eq!(r["server"]["auth"], "header");
    assert!(h.secret.is_none());
}
#[test]
fn http_key_keeps_other_headers() {
    let mut h = Owner::new();
    h.user["mcp_servers"]["demo"]["headers"] =
        json!({"authorization":"old","Accept":"application/json"});
    let r = h.ok(KEY, key());
    assert_eq!(r["env_var"], "MCP_DEMO_API_KEY");
    assert_eq!(
        h.secret,
        Some(("MCP_DEMO_API_KEY".into(), "PRIVATE".into()))
    );
    assert_eq!(
        h.user["mcp_servers"]["demo"]["headers"],
        json!({"Authorization":"Bearer ${MCP_DEMO_API_KEY}","Accept":"application/json"})
    );
}
#[test]
fn custom_reference() {
    let mut h = Owner::new();
    let mut p = key();
    p["env_var"] = json!("MCP_CUSTOM");
    let r = h.ok(KEY, p);
    assert_eq!(r["env_var"], "MCP_CUSTOM");
    assert_eq!(
        h.user["mcp_servers"]["demo"]["headers"]["Authorization"],
        "Bearer ${MCP_CUSTOM}"
    );
}
#[test]
fn stdio_key_preserves_value_and_environment() {
    let mut h = Owner::new();
    h.user["mcp_servers"]["demo"] = json!({"command":"local","env":{"OTHER":"${OTHER}"}});
    let r = h.ok(KEY, key());
    assert_eq!(
        h.secret,
        Some(("MCP_DEMO_API_KEY".into(), "bEaReR PRIVATE".into()))
    );
    assert_eq!(r["server"]["env"], json!(["MCP_DEMO_API_KEY", "OTHER"]));
    assert_eq!(
        h.user["mcp_servers"]["demo"]["env"],
        json!({"MCP_DEMO_API_KEY":"${MCP_DEMO_API_KEY}","OTHER":"${OTHER}"})
    );
}
#[test]
fn oauth_cannot_be_overwritten() {
    let mut h = Owner::new();
    h.user["mcp_servers"]["demo"]["auth"] = json!("oauth");
    h.error(KEY, key(), 4001);
}
#[test]
fn invalid_variable_and_value() {
    let mut h = Owner::new();
    for name in ["1KEY", "BAD-NAME", "A}", "A=B", "A B", "MCP_KEY\nOTHER"] {
        h.error(
            KEY,
            json!({"name":"demo","value":"PRIVATE","env_var":name}),
            4063,
        );
    }
    for value in ["", "  ", "Bearer", "Bearer   ", "a b", "a\nb", "\tPRIVATE"] {
        h.error(KEY, json!({"name":"demo","value":value}), 4063);
    }
    h.error(
        KEY,
        json!({"name":"demo","value":"PRIVATE","env_var":"PATH"}),
        4001,
    );
}
#[test]
fn invalid_transports_leave_config_untouched() {
    let mut h = Owner::new();
    let before = h.user.clone();
    for config in [
        json!({}),
        json!({"url":URL,"command":"local"}),
        json!({"url":URL,"args":["a"]}),
        json!({"command":"local","env":{"TOKEN":"PRIVATE"}}),
        json!({"url":URL,"headers":{"Authorization":"PRIVATE"}}),
        json!({"url":URL,"extra":true}),
        json!({"url":URL,"tools":{"include":[false]}}),
        json!({"command":"local","args":["Bearer PRIVATE"]}),
        json!({"url":URL,"disabled":true,"enabled":true}),
    ] {
        h.error(ADD, json!({"name":"new","config":config}), 4063);
    }
    h.error(ADD, json!({"name":"new","preset":"unknown"}), 4063);
    assert_eq!(before, h.user);
}
#[test]
fn bearer_conflicts() {
    let mut h = Owner::new();
    for config in [
        json!({"command":"local"}),
        json!({"url":URL,"auth":"oauth"}),
        json!({"url":URL,"headers":{}}),
    ] {
        h.error(
            ADD,
            json!({"name":"new","config":config,"bearer_token":"PRIVATE"}),
            4063,
        );
    }
}
#[test]
fn plugin_sources_are_read_only() {
    let mut h = Owner::new();
    h.plugin = true;
    for (op, mut p) in [(ADD, add()), (KEY, key()), (REMOVE, remove())] {
        p["name"] = json!("portable");
        h.error(op, p, 4090);
    }
}
#[test]
fn duplicate_and_missing() {
    let mut h = Owner::new();
    h.error(ADD, json!({"name":"demo","config":{"url":URL}}), 4090);
    h.error(REMOVE, json!({"name":"missing"}), 4064);
    h.error(KEY, json!({"name":"missing","value":"PRIVATE"}), 4064);
    h.user["mcp_servers"]["demo"] = json!("broken");
    h.error(ADD, json!({"name":"demo","config":{"url":URL}}), 4090);
}
#[test]
fn reject_invalid_names() {
    let mut h = Owner::new();
    for name in ["", "..", "a/b", "a:b", "a b", "."] {
        h.error(REMOVE, json!({"name":name}), 4063);
    }
}
#[test]
fn direct_calls_require_control() {
    let mut h = Owner::new();
    let mut host = Host::default();
    let mut wrapper = WithMcpServers {
        host: &mut host,
        owner: &mut h,
    };
    for (op, p) in [(ADD, add()), (KEY, key()), (REMOVE, remove())] {
        assert!(wrapper.mcp_request(&actor(&["read"]), op, &p).is_err());
    }
    assert_eq!(h.reads.get(), 0);
}
#[test]
fn per_server_management() {
    let mut h = Owner::new();
    h.mode = "managed";
    h.error(REMOVE, remove(), 4001);
    h.error(KEY, key(), 4001);
}
#[test]
fn authorization_for_exact_operation() {
    for (mode, op, p) in [
        ("add", ADD, add()),
        ("set_api_key", KEY, key()),
        ("remove", REMOVE, remove()),
    ] {
        let mut h = Owner::new();
        h.mode = mode;
        h.error(op, p, 4001);
    }
}
#[test]
fn no_partial_credential_writes() {
    for mode in ["no_secret", "race", "changed", "revoked", "locked"] {
        let mut h = Owner::new();
        h.mode = mode;
        let before = h.user.clone();
        let mut p = add();
        p["bearer_token"] = json!("PRIVATE");
        h.error(ADD, p, 4001);
        h.checks.set(0);
        h.error(KEY, key(), 4001);
        assert_eq!(before, h.user);
    }
}
#[test]
fn guarded_config_writes() {
    for mode in ["race", "changed", "revoked", "locked"] {
        for (op, p) in [(ADD, add()), (REMOVE, remove())] {
            let mut h = Owner::new();
            h.mode = mode;
            let before = h.user.clone();
            h.error(op, p, 4001);
            assert_eq!(before, h.user);
        }
    }
}

#[test]
fn reject_damaged_destination_before_writing_credentials() {
    for entry in [
        json!({"url":URL,"command":"local"}),
        json!({"url":"file:///invalid"}),
        json!({"command":""}),
        json!({"url":URL,"headers":[]}),
    ] {
        let mut h = Owner::new();
        h.user["mcp_servers"]["demo"] = entry;
        h.error(KEY, key(), 4063);
    }
}
