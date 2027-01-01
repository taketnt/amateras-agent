#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/gateway_mcp.rs"]
pub mod support;
use amateras_agent::tui_gateway::methods_tools::WithMcpServers;
use client::{actor, Handler, Host};
use fixture::json;
use support::*;

const LIST: &str = "mcp.servers.list";
const STATUS: &str = "mcp.servers.status";
const TEST: &str = "mcp.servers.test";

#[test]
fn empty_catalog_does_not_open_configuration() {
    let mut h = Owner::new();
    h.mode = "offline";
    assert_eq!(h.ok("mcp.catalog", json!({})), json!({"servers":[]}));
    assert_eq!(h.reads.get(), 0);
}

#[test]
fn merged_inventory_is_sorted_and_redacted() {
    let mut h = Owner::new();
    h.plugin = true;
    h.user["mcp_servers"]["demo"] =
        json!({"url":"https://demo.example/mcp?key=PRIVATE","headers":{"authorization":"PRIVATE"}});
    h.user["mcp_servers"]["agent"] =
        json!({"command":"server","args":["Bearer PRIVATE"],"env":{"Z":"PRIVATE","A":"PRIVATE"}});
    let rows = h.ok(LIST, json!({"profile":"work"}))["servers"].clone();
    assert_eq!(rows[0]["name"], "agent");
    assert_eq!(rows[0]["args"], json!(["***"]));
    assert_eq!(rows[0]["env"], json!(["A", "Z"]));
    assert_eq!(rows[1]["url"], URL);
    assert_eq!(rows[1]["auth"], "header");
    assert_eq!(rows[1]["source"], "config");
    assert_eq!(rows[2]["description"], "Plugin server");
    assert_eq!(rows[2]["plugin"], "extension");
    assert_eq!(rows[2]["source"], "plugin");
    assert_eq!(h.states.get(), 0);
    assert_eq!(h.probes, 0);
}
#[test]
fn local_config_shadows_plugin() {
    let mut h = Owner::new();
    h.plugin = true;
    h.user["mcp_servers"]["portable"] = json!({"command":"server"});
    let row = h.ok(LIST, json!({}))["servers"][1].clone();
    assert_eq!(row["source"], "config");
    assert!(row["description"].is_null());
    assert_eq!(row["transport"], "stdio");
}
#[test]
fn status_is_cache_only() {
    let mut h = Owner::new();
    for name in ["live", "busy", "failed", "lazy", "off"] {
        h.user["mcp_servers"][name] = json!({"command":"server","enabled":name!="off"});
    }
    let result = h.ok(STATUS, json!({}));
    assert!(result["checked_at"].as_u64().unwrap() > 0);
    let rows = result["servers"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    for (row, state) in rows.iter().zip([
        "connecting",
        "configured",
        "failed",
        "lazy",
        "connected",
        "disabled",
    ]) {
        assert_eq!(row["status"], state);
        assert_eq!(row["tools"], if state == "connected" { 9 } else { 0 });
        assert_eq!(row["connected"], state == "connected");
        assert_eq!(row["needs_auth"], state == "failed");
        assert_eq!(row["disabled"], state == "disabled");
    }
    assert_eq!(h.states.get(), 6);
    assert_eq!(h.probes, 0);
}
#[test]
fn oauth_presence_and_missing_token() {
    let mut h = Owner::new();
    h.user["mcp_servers"]["demo"]["auth"] = json!("oauth");
    for present in [false, true] {
        if present {
            h.mode = "token";
        }
        let list = h.ok(LIST, json!({}));
        assert_eq!(list["servers"][0]["oauth_tokens_present"], present);
        let result = h.ok(TEST, json!({"name":"demo"}));
        assert_eq!(result["ok"], present);
        assert_eq!(result["oauth_needed"], true);
        assert_eq!(result["oauth_tokens_present"], present);
        assert_eq!(h.probes, usize::from(present));
    }
}
#[test]
fn test_prefers_live_and_refresh_bypasses_cache() {
    let mut h = Owner::new();
    h.mode = "cached";
    h.user["mcp_servers"]["demo"]["tools"] = json!({"exclude":["skip"]});
    for refresh in [false, true] {
        let r = h.ok(TEST, json!({"name":"demo","refresh":refresh}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(
            r["tools"],
            json!([{"name":if refresh{"fresh"}else{"cached"},"schema_chars":24,"description":""}])
        );
        assert_eq!(r["prompts"], 2);
        assert_eq!(r["resources"], 3);
        assert_eq!(h.probes, usize::from(refresh));
    }
}
#[test]
fn probe_failures_are_result_values() {
    for mode in ["timeout", "bad", "connect", "list_tools"] {
        let mut h = Owner::new();
        h.mode = mode;
        let r = h.ok(TEST, json!({"name":"demo"}));
        assert_eq!(r["ok"], false);
        assert_eq!(r["tools"], json!([]));
        assert_eq!(
            r["error"],
            if mode == "timeout" {
                "connect_failed"
            } else {
                "probe_failed"
            }
        );
        assert_eq!(h.probes, usize::from(matches!(mode, "timeout" | "bad")));
    }
}
#[test]
fn permissions_filter_before_status() {
    let mut h = Owner::new();
    h.mode = "get";
    for op in [LIST, STATUS] {
        assert_eq!(h.ok(op, json!({}))["servers"], json!([]));
    }
    assert_eq!(h.states.get(), 0);
    h.error(TEST, json!({"name":"demo"}), 4001);
    assert_eq!(h.probes, 0);
}
#[test]
fn test_requires_control_even_on_direct_call() {
    let mut h = Owner::new();
    let mut host = Host::default();
    let mut wrapper = WithMcpServers {
        host: &mut host,
        owner: &mut h,
    };
    let a = actor(&["read"]);
    assert!(wrapper
        .mcp_request(&a, TEST, &json!({"name":"demo"}))
        .is_err());
    assert!(wrapper.mcp_request(&a, LIST, &json!({})).is_ok());
    assert_eq!(h.reads.get(), 1);
}
#[test]
fn foreign_and_revoked_never_read() {
    let mut h = Owner::new();
    h.error(LIST, json!({"profile":"other"}), 4001);
    h.mode = "revoked";
    h.error(STATUS, json!({}), 4001);
    assert_eq!(h.reads.get(), 0);
}
#[test]
fn generation_change_discards_results() {
    for op in [LIST, STATUS, TEST] {
        let mut h = Owner::new();
        h.mode = if op == TEST { "during" } else { "changed" };
        h.error(
            op,
            if op == TEST {
                json!({"name":"demo"})
            } else {
                json!({})
            },
            4001,
        );
    }
}
#[test]
fn missing_entry_and_unavailable_configuration() {
    let mut h = Owner::new();
    h.error(TEST, json!({"name":"missing"}), 4064);
    h.mode = "offline";
    h.error(LIST, json!({}), 5024);
    h.mode = "";
    h.user = json!({"mcp_servers":[]});
    h.error(STATUS, json!({}), 5024);
}
#[test]
fn unmounted_method_does_not_reach_generic_handler() {
    let r = client::rpc(&mut client::link(), &mut Host::default(), LIST, json!({}));
    assert_eq!(r["error"]["code"], -32601);
}
