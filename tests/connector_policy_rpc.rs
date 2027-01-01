#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/connector_accounts.rs"]
pub mod support;
use fixture::json;
use support::*;

use amateras_agent::tools::connectors::portal::policy::{
    compose_connector_write, compose_tools_write, member_allows, valid_slug,
};
use fixture::Value;
fn toggle(key: &str, enabled: bool) -> Value {
    json!({"expected_revision":REV,"change":{"type":"connector","connector":key,"enabled":enabled}})
}
fn tools(disabled: Value) -> Value {
    json!({"expected_revision":REV,"change":{"type":"tools","connector":"mail","disabled_tools":disabled}})
}
fn deny() -> Value {
    json!({"mode":"deny","disabled_connectors":["mail","other"],"tools":{"other":["list"]}})
}
fn allow() -> Value {
    json!({"mode":"allow","connectors":["other"],"tools":{},"tags":{"enable":["ok"]}})
}
fn member(body: Value) -> Owner {
    let mut h = owner();
    h.policy = policy(body);
    h
}

#[test]
fn projection_keeps_layers_and_tags() {
    let mut h = member(allow());
    let result = h.ok(GET, json!({}));
    assert_eq!(result, h.policy);
    assert_eq!(result["layers"][2]["body"]["tags"]["enable"], json!(["ok"]));
    assert!(h.changes.is_empty());
}
#[test]
fn all_effective_modes() {
    for mut body in [
        allow(),
        deny(),
        json!({"mode":"unrestricted"}),
        json!({"mode":"deny-all"}),
    ] {
        let mut h = member(body.clone());
        body["version"] = json!(1);
        body["issued_at_ms"] = json!(100);
        body["revision"] = json!(NEXT);
        h.policy["effective"] = body.clone();
        assert_eq!(h.ok(GET, json!({}))["effective"], body);
    }
}
#[test]
fn duplicate_layers_are_ambiguous() {
    let mut h = owner();
    h.policy["layers"][0]["kind"] = json!("member");
    h.err(GET, json!({}), 5034, "policy_unavailable");
    h.err(SET, toggle("mail", true), 5034, "policy_unavailable");
    assert!(h.changes.is_empty());
}
#[test]
fn invalid_effective_is_not_forwarded() {
    let mut h = owner();
    h.policy["effective"]["private"] = json!("PRIVATE");
    h.err(SET, toggle("mail", false), 5034, "policy_unavailable");
    assert!(h.changes.is_empty());
}
#[test]
fn disabling_only_edits_current_profile() {
    for body in [
        allow(),
        deny(),
        json!({"mode":"unrestricted"}),
        json!({"mode":"deny-all"}),
    ] {
        let mut h = member(body);
        let result = h.ok(SET, toggle("mail", false));
        assert_eq!(result, json!({"revision":REV,"effective":effective()}));
        assert_eq!(
            h.changes,
            vec![json!({"tools.connectors.disabled_connectors":["drive","mail"]})]
        );
    }
}
#[test]
fn no_member_layer_uses_supplied_revision() {
    let mut h = owner();
    h.policy["layers"].as_array_mut().unwrap().pop();
    let result = h.ok(SET, toggle("drive", true));
    assert_eq!(result["revision"], REV);
    assert_eq!(
        h.changes,
        vec![json!({"tools.connectors.disabled_connectors":[]})]
    );
}
#[test]
fn lift_restriction_before_editing_profile() {
    for (body, expected) in [
        (allow(), json!({"connectors":["other","mail"]})),
        (deny(), json!({"disabledConnectors":["other"]})),
        (json!({"mode":"deny-all"}), json!({"connectors":["mail"]})),
    ] {
        let mut h = member(body);
        let out = h.ok(SET, toggle("mail", true));
        assert_eq!(out["revision"], NEXT);
        let mut patch = expected;
        patch["scope"] = json!("member");
        patch["expectedRevision"] = json!(REV);
        assert_eq!(
            h.changes,
            vec![
                patch,
                json!({"tools.connectors.disabled_connectors":["drive"]})
            ]
        );
    }
}
#[test]
fn existing_permission_avoids_member_write() {
    for body in [
        allow(),
        json!({"mode":"deny","disabled_connectors":[],"tools":{}}),
        json!({"mode":"unrestricted"}),
    ] {
        let mut h = member(body);
        h.ok(SET, toggle("other", true));
        assert_eq!(h.changes.len(), 1);
        assert!(h.changes[0].get("scope").is_none());
    }
}
#[test]
fn tools_patch_preserves_member_selection() {
    let mut h =
        member(json!({"mode":"allow","connectors":["other","mail"],"tools":{"other":["x"]}}));
    h.ok(SET, tools(json!(["send", "read"])));
    assert_eq!(
        h.changes,
        vec![
            json!({"scope":"member","expectedRevision":REV,"connectors":["other","mail"],"tools":{"mail":["send","read"]}})
        ]
    );
    assert_eq!(h.attempts, 0);
}
#[test]
fn clear_tools_without_member_layer() {
    let mut h = owner();
    h.policy["layers"] = json!([]);
    h.ok(SET, tools(json!([])));
    assert_eq!(
        h.changes,
        vec![
            json!({"scope":"member","expectedRevision":REV,"disabledConnectors":[],"tools":{"mail":[]}})
        ]
    );
}
#[test]
fn cannot_edit_tools_on_disabled_connector() {
    for body in [allow(), deny(), json!({"mode":"deny-all"})] {
        let mut h = member(body);
        h.err(SET, tools(json!(["read"])), 4000, "invalid_policy");
        assert!(h.changes.is_empty());
    }
}
#[test]
fn invalid_tool_inputs() {
    let mut h = owner();
    for list in [
        json!([""]),
        json!([" "]),
        json!(["foo\nbar"]),
        json!(["a".repeat(257)]),
    ] {
        h.err(SET, tools(list), 4000, "invalid_policy");
    }
    assert!(h.changes.is_empty());
    h.ok(SET, tools(json!(["x".repeat(256)])));
}
#[test]
fn invalid_slug_precedes_policy_read() {
    let mut h = owner();
    for key in ["", "-mail", "_mail", "a/b", "A", "a b", "a:", "日本"] {
        assert!(!valid_slug(key));
        h.err(SET, toggle(key, false), 4000, "invalid_policy");
    }
    assert_eq!(h.reads.get(), 0);
    assert!(valid_slug("2a_x-1"));
}
#[test]
fn stale_revision_prevents_shared_update() {
    for body in [toggle("mail", true), tools(json!([]))] {
        let mut h = if body["change"]["type"] == "tools" {
            owner()
        } else {
            member(deny())
        };
        h.policy["layers"][2]["revision"] = json!(NEXT);
        h.err(SET, body, 4090, "policy_conflict");
        assert!(h.changes.is_empty());
    }
}
#[test]
fn profile_only_change_uses_latest_revision() {
    let mut h = owner();
    h.policy["layers"][2]["revision"] = json!(NEXT);
    let r = h.ok(SET, toggle("drive", true));
    assert_eq!(r["revision"], NEXT);
    assert_eq!(h.attempts, 1);
}
#[test]
fn failed_member_write_never_enables_profile() {
    for (failure, code, reason) in [
        (Failure::PolicyConflict, 4090, "policy_conflict"),
        (Failure::OrganizationRequired, 4090, "org_required"),
        (Failure::OrganizationDenied, 4030, "org_access_denied"),
        (Failure::Forbidden, 4030, "forbidden_scope"),
        (Failure::InvalidPolicy, 4000, "invalid_policy"),
    ] {
        let mut h = member(deny());
        h.refusal = Some(failure);
        h.err(SET, toggle("mail", true), code, reason);
        assert_eq!(h.attempts, 0);
    }
}
#[test]
fn malformed_commit_result_prevents_local_write() {
    let mut h = member(deny());
    h.mode = "invalid";
    h.err(SET, toggle("mail", true), 5034, "policy_unavailable");
    assert_eq!(h.attempts, 0);
}
#[test]
fn version_conflict_rereads_profile_and_preserves_new_selection() {
    let mut h = owner();
    h.mode = "retry";
    h.ok(SET, toggle("mail", false));
    assert_eq!(h.attempts, 2);
    assert_eq!(
        h.changes,
        vec![json!({"tools.connectors.disabled_connectors":["another","mail"]})]
    );
}
#[test]
fn store_errors_and_bounded_retries() {
    for (mode, count) in [("busy", 5), ("store_error", 1)] {
        let mut h = owner();
        h.mode = mode;
        h.err(SET, toggle("mail", false), 5034, "policy_unavailable");
        assert_eq!(h.attempts, count);
    }
}
#[test]
fn ownership_rechecked_on_every_retry() {
    let mut h = owner();
    h.mode = "retry";
    h.revoke_at = 5;
    h.err(SET, toggle("mail", false), 4001, "not_owner");
    assert_eq!(h.attempts, 1);
    assert!(h.changes.is_empty());
}
#[test]
fn disabled_backend_is_not_globally_enabled() {
    let mut h = owner();
    h.config = json!({"tools":{"connectors":false}});
    h.ok(SET, toggle("mail", true));
    assert_eq!(
        h.changes,
        vec![json!({"tools.connectors":{"enabled":false,"disabled_connectors":[]}})]
    );
}
#[test]
fn composition_matches_membership() {
    for body in [
        None,
        Some(deny()),
        Some(allow()),
        Some(json!({"mode":"deny-all"})),
    ] {
        for key in ["other", "mail", "new"] {
            for enabled in [true, false] {
                let patch = compose_connector_write(body.as_ref(), key, enabled).unwrap();
                let next = if let Some(keys) = patch.get("connectors") {
                    json!({"mode":"allow","connectors":keys})
                } else {
                    json!({"mode":"deny","disabled_connectors":patch["disabledConnectors"]})
                };
                assert_eq!(member_allows(Some(&next), key), Ok(enabled));
                assert_eq!(compose_tools_write(Some(&next), key, &[]).is_ok(), enabled);
            }
        }
    }
}
