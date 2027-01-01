#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/connector_accounts.rs"]
pub mod support;
use fixture::json;
use support::*;

use client::{actor, Handler, Host};

#[test]
fn catalog_public_and_member() {
    for access in [Access::Public, Access::Member] {
        let mut h = owner();
        h.access = access;
        let r = h.ok(CATALOG, json!({"profile":"work"}));
        assert_eq!(r["connectors"][0]["slug"], "mail");
        assert_eq!(r["connectors"][0]["logo_url"], "https://image.example/logo");
        assert_eq!(h.reads.get(), 1);
        assert!(h.changes.is_empty());
    }
}
#[test]
fn catalog_drops_url_credentials() {
    let mut h = owner();
    h.mode = "unsafe";
    assert!(h.ok(CATALOG, json!({}))["connectors"][0]["logo_url"].is_null());
}
#[test]
fn malformed_catalog_is_not_a_partial_success() {
    for mode in ["invalid", "duplicate"] {
        let mut h = owner();
        h.mode = mode;
        h.err(CATALOG, json!({}), 5034, "catalog_unavailable");
    }
}
#[test]
fn signed_out_never_reads_private_data() {
    let mut h = owner();
    h.access = Access::Public;
    assert_eq!(h.ok(ACCOUNTS, json!({})), json!({"accounts":[]}));
    for (op, p) in [
        (RENAME, json!({"connection_id":"a","alias":"new"})),
        (REMOVE, json!({"connection_id":"b"})),
        (TOOLS, json!({"slug":"mail"})),
        (GET, json!({})),
    ] {
        h.err(op, p, 4030, "forbidden_scope");
    }
    assert_eq!(h.reads.get(), 0);
    assert!(h.queries.is_empty());
    assert!(h.changes.is_empty());
}
#[test]
fn account_field_projection_and_filter() {
    let mut h = owner();
    h.rows[0]["disabled"] = json!(true);
    h.rows[0]["statusReason"] = json!("expired");
    let all = h.ok(ACCOUNTS, json!({}));
    assert_eq!(all["accounts"].as_array().unwrap().len(), 3);
    let mail = h.ok(ACCOUNTS, json!({"connector":"mail"}));
    let a = &mail["accounts"][0];
    assert_eq!(a["connection_id"], "a");
    assert_eq!(a["created_at"], "2026");
    assert_eq!(a["updated_at"], "2027");
    assert_eq!(a["status_reason"], "expired");
    assert_eq!(a["disabled"], true);
    assert_eq!(mail["accounts"][1]["disabled"], false);
    assert_eq!(mail["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(
        h.ok(ACCOUNTS, json!({"connector":"none"})),
        json!({"accounts":[]})
    );
}
#[test]
fn reject_bad_and_ambiguous_account_rows() {
    for (field, value) in [
        ("connectionId", "b"),
        ("connectionId", " "),
        ("connector", "Bad Name"),
        ("status", "other"),
    ] {
        let mut h = owner();
        h.rows[0][field] = json!(value);
        h.err(ACCOUNTS, json!({}), 5034, "accounts_unavailable");
        h.err(
            REMOVE,
            json!({"connection_id":"b"}),
            5034,
            "accounts_unavailable",
        );
        assert!(h.changes.is_empty());
    }
}
#[test]
fn rename_and_remove_selected_connection() {
    let mut h = owner();
    let r = h.ok(RENAME, json!({"connection_id":"a","alias":"inbox-2"}));
    assert_eq!(r["alias"], "inbox-2");
    assert_eq!(r["connection_id"], "a");
    let gone = h.ok(REMOVE, json!({"connection_id":"a"}));
    assert_eq!(
        gone,
        json!({"connection_id":"a","connector":"mail","status":"removed"})
    );
    assert_eq!(h.rows.len(), 2);
    assert_eq!(h.rows[0]["connectionId"], "b");
    assert_eq!(h.changes.len(), 2);
}
#[test]
fn alias_conflict_is_per_connector() {
    let mut h = owner();
    h.err(
        RENAME,
        json!({"connection_id":"a","alias":"second"}),
        4090,
        "alias_taken",
    );
    assert!(h.changes.is_empty());
    h.ok(RENAME, json!({"connection_id":"a","alias":"third"}));
    assert_eq!(h.changes.len(), 1);
}
#[test]
fn account_id_must_be_visible() {
    let mut h = owner();
    h.err(
        REMOVE,
        json!({"connection_id":"unknown"}),
        4041,
        "connection_not_found",
    );
    h.err(
        RENAME,
        json!({"connection_id":"unknown","alias":"mail"}),
        4041,
        "connection_not_found",
    );
    h.err(
        REMOVE,
        json!({"connection_id":" bad"}),
        4000,
        "invalid_params",
    );
    assert!(h.changes.is_empty());
}
#[test]
fn host_errors_keep_public_reason() {
    for (failure, code, reason) in [
        (Failure::AliasTaken, 4090, "alias_taken"),
        (Failure::MissingAccount, 4041, "connection_not_found"),
        (Failure::OrganizationRequired, 4090, "org_required"),
    ] {
        let mut h = owner();
        h.refusal = Some(failure);
        h.err(
            RENAME,
            json!({"connection_id":"a","alias":"mail"}),
            code,
            reason,
        );
    }
}
#[test]
fn mismatched_mutation_response_rejected() {
    let mut h = owner();
    h.mode = "foreign";
    h.err(
        RENAME,
        json!({"connection_id":"a","alias":"ok"}),
        5034,
        "accounts_unavailable",
    );
    h.mode = "invalid";
    h.err(
        REMOVE,
        json!({"connection_id":"b"}),
        5034,
        "accounts_unavailable",
    );
}
#[test]
fn cached_and_explicit_tool_refresh() {
    let mut h = owner();
    let old = h.ok(TOOLS, json!({"slug":"mail"}));
    assert_eq!(old["source"], "cache");
    assert_eq!(old["tools"][0]["facet"], "read");
    let fresh = h.ok(TOOLS, json!({"slug":"mail","refresh":true}));
    assert_eq!(fresh["source"], "revalidated");
    assert_eq!(
        h.queries,
        vec![("mail".into(), false), ("mail".into(), true)]
    );
}
#[test]
fn invalid_tool_slug_does_not_refresh() {
    let mut h = owner();
    for name in ["", "-mail", "Mail", "a/b", "../", "mail\n"] {
        h.err(
            TOOLS,
            json!({"slug":name,"refresh":true}),
            4041,
            "connector_not_found",
        );
    }
    assert!(h.queries.is_empty());
}
#[test]
fn invalid_or_foreign_tools_fail_closed() {
    for mode in ["invalid", "foreign", "duplicate"] {
        let mut h = owner();
        h.mode = mode;
        h.err(TOOLS, json!({"slug":"mail"}), 5034, "tools_unavailable");
    }
}
#[test]
fn direct_calls_require_control_and_valid_input() {
    let mut h = owner();
    let mut host = Host::default();
    let mut wrapper = WithConnectorAccounts {
        host: &mut host,
        owner: &mut h,
    };
    let a = actor(&["read"]);
    assert!(wrapper
        .connector_account(&a, REMOVE, &json!({"connection_id":"a"}))
        .is_err());
    let a = actor(&["read", "control"]);
    for alias in [
        "",
        "Bad",
        "with space",
        "not_allowed",
        "-bad",
        "abcdefghijklmnopqrstuvwxyz1234567",
    ] {
        assert_eq!(
            wrapper.connector_account(&a, RENAME, &json!({"connection_id":"a","alias":alias})),
            Err(Failure::Invalid)
        );
    }
    assert_eq!(h.reads.get(), 0);
}
#[test]
fn owner_change_discards_reads_and_stops_writes() {
    for (method, p) in [
        (ACCOUNTS, json!({})),
        (CATALOG, json!({})),
        (REMOVE, json!({"connection_id":"a"})),
        (RENAME, json!({"connection_id":"a","alias":"new"})),
    ] {
        let mut h = owner();
        h.revoke_at = 2;
        h.err(method, p, 4001, "not_owner");
        assert!(h.changes.is_empty());
    }
}
#[test]
fn foreign_profile_and_denied_organization() {
    let mut h = owner();
    h.err(
        ACCOUNTS,
        json!({"profile":"other"}),
        4001,
        "profile_mismatch",
    );
    assert_eq!(h.checks.get(), 0);
    h.mode = "denied";
    h.err(CATALOG, json!({}), 4030, "org_access_denied");
    assert_eq!(h.reads.get(), 0);
}
#[test]
fn no_generic_fallback() {
    let response = client::rpc(
        &mut client::link(),
        &mut Host::default(),
        CATALOG,
        json!({}),
    );
    assert_eq!(response["error"]["code"], -32601);
}
