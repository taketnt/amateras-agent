#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/policy.rs"]
pub mod policy;
#[path = "transfer/reset.rs"]
pub mod reset;
use policy::*;

#[path = "transfer/deferred.rs"]
pub mod pending;
use client::*;
use pending::*;
mod acceptance {
    use super::*;
    fn check(depth: usize, kind: &str, scenario: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner {
            persistent: true,
            ..Default::default()
        };
        let mut t = link();
        rpc(
            &mut t,
            &mut Host::default(),
            "session.resume",
            json!({"session_id":root()}),
        );
        let original = stored(&db);
        admit(&db, &target, "started", Some(1));
        let id = match scenario {
            "unicode" => "変更🔧".into(),
            "limit" => "a".repeat(1024),
            _ => "copy".into(),
        };
        let p = request(kind, &id);
        let mut send = |host: &mut Owner, p: Value| {
            rpc(
                &mut t,
                &mut WithDeferredPolicy {
                    host,
                    runtime: &repo,
                    profile: "work",
                    epoch: 4,
                },
                "session.mutate",
                p,
            )
        };
        let answer = send(&mut h, p.clone());
        let result = &answer["result"];
        assert_eq!(result["status"], "deferred", "{answer}");
        assert_eq!(result["revision"], 0);
        assert_eq!(result["execution_generation"], 0);
        assert_eq!(result["operation"], p["operation"]);
        if kind == "reset" {
            assert_eq!(result["model"], "profile-default")
        } else if p["operation"] == "model" {
            assert_eq!(result["model"], p["payload"]["model"])
        } else {
            assert_eq!(result["effort"], p["payload"]["effort"])
        }
        assert_eq!(stored(&db), original);
        assert!(h.events.is_empty());
        assert_eq!(h.times("model"), 0);
        let slot = deferred(&db);
        let entry = if p["operation"] == "model" {
            &slot
        } else {
            &slot["reasoning"]
        };
        assert_eq!(entry["request_id"], id);
        assert_eq!(entry["principal_id"], "owner");
        assert_eq!(entry["payload"], p["payload"]);
        assert!(!answer.to_string().contains("application_id"));
        match scenario {
            "idle_retry" => finish(&db),
            "applied_retry" => {
                finish(&db);
                assert!(drain(&repo, &mut h, false).unwrap().is_empty());
                assert!(deferred(&db).is_null());
                assert_eq!(count(&h, "commit"), 1)
            }
            "replacement" => {
                assert_eq!(
                    send(
                        &mut h,
                        request(
                            if p["operation"] == "model" {
                                "other"
                            } else {
                                "low"
                            },
                            "replace"
                        )
                    )["result"]["status"],
                    "deferred"
                );
                assert_ne!(deferred(&db), slot)
            }
            "conflict" => {
                assert!(send(
                    &mut h,
                    request(
                        if p["operation"] == "model" {
                            "low"
                        } else {
                            "other"
                        },
                        &id
                    )
                )
                .get("error")
                .is_some());
                assert_eq!(slot, deferred(&db))
            }
            _ => {}
        }
        let before = deferred(&db);
        let events = h.events.clone();
        assert_eq!(send(&mut h, p), answer);
        assert_eq!(deferred(&db), before);
        assert_eq!(h.events, events);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_normal, 0, "model", "normal");
    case!(root_model_unicode, 0, "model", "unicode");
    case!(root_model_limit, 0, "model", "limit");
    case!(root_model_idle_retry, 0, "model", "idle_retry");
    case!(root_model_applied_retry, 0, "model", "applied_retry");
    case!(root_model_replacement, 0, "model", "replacement");
    case!(root_model_conflict, 0, "model", "conflict");
    case!(root_inline_normal, 0, "inline", "normal");
    case!(root_inline_unicode, 0, "inline", "unicode");
    case!(root_inline_limit, 0, "inline", "limit");
    case!(root_inline_idle_retry, 0, "inline", "idle_retry");
    case!(root_inline_applied_retry, 0, "inline", "applied_retry");
    case!(root_inline_replacement, 0, "inline", "replacement");
    case!(root_inline_conflict, 0, "inline", "conflict");
    case!(root_reset_normal, 0, "reset", "normal");
    case!(root_reset_unicode, 0, "reset", "unicode");
    case!(root_reset_limit, 0, "reset", "limit");
    case!(root_reset_idle_retry, 0, "reset", "idle_retry");
    case!(root_reset_applied_retry, 0, "reset", "applied_retry");
    case!(root_reset_replacement, 0, "reset", "replacement");
    case!(root_reset_conflict, 0, "reset", "conflict");
    case!(root_other_normal, 0, "other", "normal");
    case!(root_other_unicode, 0, "other", "unicode");
    case!(root_other_limit, 0, "other", "limit");
    case!(root_other_idle_retry, 0, "other", "idle_retry");
    case!(root_other_applied_retry, 0, "other", "applied_retry");
    case!(root_other_replacement, 0, "other", "replacement");
    case!(root_other_conflict, 0, "other", "conflict");
    case!(root_reasoning_normal, 0, "reasoning", "normal");
    case!(root_reasoning_unicode, 0, "reasoning", "unicode");
    case!(root_reasoning_limit, 0, "reasoning", "limit");
    case!(root_reasoning_idle_retry, 0, "reasoning", "idle_retry");
    case!(
        root_reasoning_applied_retry,
        0,
        "reasoning",
        "applied_retry"
    );
    case!(root_reasoning_replacement, 0, "reasoning", "replacement");
    case!(root_reasoning_conflict, 0, "reasoning", "conflict");
    case!(root_clear_normal, 0, "clear", "normal");
    case!(root_clear_unicode, 0, "clear", "unicode");
    case!(root_clear_limit, 0, "clear", "limit");
    case!(root_clear_idle_retry, 0, "clear", "idle_retry");
    case!(root_clear_applied_retry, 0, "clear", "applied_retry");
    case!(root_clear_replacement, 0, "clear", "replacement");
    case!(root_clear_conflict, 0, "clear", "conflict");
    case!(root_persistent_normal, 0, "persistent", "normal");
    case!(root_persistent_unicode, 0, "persistent", "unicode");
    case!(root_persistent_limit, 0, "persistent", "limit");
    case!(root_persistent_idle_retry, 0, "persistent", "idle_retry");
    case!(
        root_persistent_applied_retry,
        0,
        "persistent",
        "applied_retry"
    );
    case!(root_persistent_replacement, 0, "persistent", "replacement");
    case!(root_persistent_conflict, 0, "persistent", "conflict");
    case!(child_model_normal, 1, "model", "normal");
    case!(child_model_unicode, 1, "model", "unicode");
    case!(child_model_limit, 1, "model", "limit");
    case!(child_model_idle_retry, 1, "model", "idle_retry");
    case!(child_model_applied_retry, 1, "model", "applied_retry");
    case!(child_model_replacement, 1, "model", "replacement");
    case!(child_model_conflict, 1, "model", "conflict");
    case!(child_inline_normal, 1, "inline", "normal");
    case!(child_inline_unicode, 1, "inline", "unicode");
    case!(child_inline_limit, 1, "inline", "limit");
    case!(child_inline_idle_retry, 1, "inline", "idle_retry");
    case!(child_inline_applied_retry, 1, "inline", "applied_retry");
    case!(child_inline_replacement, 1, "inline", "replacement");
    case!(child_inline_conflict, 1, "inline", "conflict");
    case!(child_reset_normal, 1, "reset", "normal");
    case!(child_reset_unicode, 1, "reset", "unicode");
    case!(child_reset_limit, 1, "reset", "limit");
    case!(child_reset_idle_retry, 1, "reset", "idle_retry");
    case!(child_reset_applied_retry, 1, "reset", "applied_retry");
    case!(child_reset_replacement, 1, "reset", "replacement");
    case!(child_reset_conflict, 1, "reset", "conflict");
    case!(child_other_normal, 1, "other", "normal");
    case!(child_other_unicode, 1, "other", "unicode");
    case!(child_other_limit, 1, "other", "limit");
    case!(child_other_idle_retry, 1, "other", "idle_retry");
    case!(child_other_applied_retry, 1, "other", "applied_retry");
    case!(child_other_replacement, 1, "other", "replacement");
    case!(child_other_conflict, 1, "other", "conflict");
    case!(child_reasoning_normal, 1, "reasoning", "normal");
    case!(child_reasoning_unicode, 1, "reasoning", "unicode");
    case!(child_reasoning_limit, 1, "reasoning", "limit");
    case!(child_reasoning_idle_retry, 1, "reasoning", "idle_retry");
    case!(
        child_reasoning_applied_retry,
        1,
        "reasoning",
        "applied_retry"
    );
    case!(child_reasoning_replacement, 1, "reasoning", "replacement");
    case!(child_reasoning_conflict, 1, "reasoning", "conflict");
    case!(child_clear_normal, 1, "clear", "normal");
    case!(child_clear_unicode, 1, "clear", "unicode");
    case!(child_clear_limit, 1, "clear", "limit");
    case!(child_clear_idle_retry, 1, "clear", "idle_retry");
    case!(child_clear_applied_retry, 1, "clear", "applied_retry");
    case!(child_clear_replacement, 1, "clear", "replacement");
    case!(child_clear_conflict, 1, "clear", "conflict");
    case!(child_persistent_normal, 1, "persistent", "normal");
    case!(child_persistent_unicode, 1, "persistent", "unicode");
    case!(child_persistent_limit, 1, "persistent", "limit");
    case!(child_persistent_idle_retry, 1, "persistent", "idle_retry");
    case!(
        child_persistent_applied_retry,
        1,
        "persistent",
        "applied_retry"
    );
    case!(child_persistent_replacement, 1, "persistent", "replacement");
    case!(child_persistent_conflict, 1, "persistent", "conflict");
    case!(grandchild_model_normal, 2, "model", "normal");
    case!(grandchild_model_unicode, 2, "model", "unicode");
    case!(grandchild_model_limit, 2, "model", "limit");
    case!(grandchild_model_idle_retry, 2, "model", "idle_retry");
    case!(grandchild_model_applied_retry, 2, "model", "applied_retry");
    case!(grandchild_model_replacement, 2, "model", "replacement");
    case!(grandchild_model_conflict, 2, "model", "conflict");
    case!(grandchild_inline_normal, 2, "inline", "normal");
    case!(grandchild_inline_unicode, 2, "inline", "unicode");
    case!(grandchild_inline_limit, 2, "inline", "limit");
    case!(grandchild_inline_idle_retry, 2, "inline", "idle_retry");
    case!(
        grandchild_inline_applied_retry,
        2,
        "inline",
        "applied_retry"
    );
    case!(grandchild_inline_replacement, 2, "inline", "replacement");
    case!(grandchild_inline_conflict, 2, "inline", "conflict");
    case!(grandchild_reset_normal, 2, "reset", "normal");
    case!(grandchild_reset_unicode, 2, "reset", "unicode");
    case!(grandchild_reset_limit, 2, "reset", "limit");
    case!(grandchild_reset_idle_retry, 2, "reset", "idle_retry");
    case!(grandchild_reset_applied_retry, 2, "reset", "applied_retry");
    case!(grandchild_reset_replacement, 2, "reset", "replacement");
    case!(grandchild_reset_conflict, 2, "reset", "conflict");
    case!(grandchild_other_normal, 2, "other", "normal");
    case!(grandchild_other_unicode, 2, "other", "unicode");
    case!(grandchild_other_limit, 2, "other", "limit");
    case!(grandchild_other_idle_retry, 2, "other", "idle_retry");
    case!(grandchild_other_applied_retry, 2, "other", "applied_retry");
    case!(grandchild_other_replacement, 2, "other", "replacement");
    case!(grandchild_other_conflict, 2, "other", "conflict");
    case!(grandchild_reasoning_normal, 2, "reasoning", "normal");
    case!(grandchild_reasoning_unicode, 2, "reasoning", "unicode");
    case!(grandchild_reasoning_limit, 2, "reasoning", "limit");
    case!(
        grandchild_reasoning_idle_retry,
        2,
        "reasoning",
        "idle_retry"
    );
    case!(
        grandchild_reasoning_applied_retry,
        2,
        "reasoning",
        "applied_retry"
    );
    case!(
        grandchild_reasoning_replacement,
        2,
        "reasoning",
        "replacement"
    );
    case!(grandchild_reasoning_conflict, 2, "reasoning", "conflict");
    case!(grandchild_clear_normal, 2, "clear", "normal");
    case!(grandchild_clear_unicode, 2, "clear", "unicode");
    case!(grandchild_clear_limit, 2, "clear", "limit");
    case!(grandchild_clear_idle_retry, 2, "clear", "idle_retry");
    case!(grandchild_clear_applied_retry, 2, "clear", "applied_retry");
    case!(grandchild_clear_replacement, 2, "clear", "replacement");
    case!(grandchild_clear_conflict, 2, "clear", "conflict");
    case!(grandchild_persistent_normal, 2, "persistent", "normal");
    case!(grandchild_persistent_unicode, 2, "persistent", "unicode");
    case!(grandchild_persistent_limit, 2, "persistent", "limit");
    case!(
        grandchild_persistent_idle_retry,
        2,
        "persistent",
        "idle_retry"
    );
    case!(
        grandchild_persistent_applied_retry,
        2,
        "persistent",
        "applied_retry"
    );
    case!(
        grandchild_persistent_replacement,
        2,
        "persistent",
        "replacement"
    );
    case!(grandchild_persistent_conflict, 2, "persistent", "conflict");
}
mod gate {
    use super::*;
    fn check(depth: usize, op: &str, kind: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner::default();
        let mut t = link();
        if kind != "detached" {
            rpc(
                &mut t,
                &mut Host::default(),
                "session.resume",
                json!({"session_id":root()}),
            );
        }
        admit(&db, &target, "started", Some(1));
        let mut p = standard(op);
        let expected = match kind {
            "denied" => {
                h.deny = Some(1);
                "permission_denied"
            }
            "revoked" => {
                h.revoked = true;
                "permission_denied"
            }
            "detached" | "wrong_profile" => "permission_denied",
            "stale" => "stale_epoch",
            "generation" => {
                p["expected_generation"] = json!(1);
                "stale_generation"
            }
            "revision" => {
                p["expected_revision"] = json!(1);
                "revision_conflict"
            }
            "bad_payload" => {
                p["payload"] = json!({});
                "invalid_params"
            }
            _ => {
                p["request_id"] = json!("");
                "invalid_params"
            }
        };
        let result = rpc(
            &mut t,
            &mut WithDeferredPolicy {
                host: &mut h,
                runtime: &repo,
                epoch: if kind == "stale" { 3 } else { 4 },
                profile: if kind == "wrong_profile" {
                    "bad"
                } else {
                    "work"
                },
            },
            "session.mutate",
            p,
        );
        assert_eq!(result["error"]["message"], expected, "{result}");
        assert!(deferred(&db).is_null());
        assert!(h.events.is_empty());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_denied, 0, "model", "denied");
    case!(root_model_detached, 0, "model", "detached");
    case!(root_model_stale, 0, "model", "stale");
    case!(root_model_wrong_profile, 0, "model", "wrong_profile");
    case!(root_model_generation, 0, "model", "generation");
    case!(root_model_revision, 0, "model", "revision");
    case!(root_model_bad_payload, 0, "model", "bad_payload");
    case!(root_model_no_id, 0, "model", "no_id");
    case!(root_model_revoked, 0, "model", "revoked");
    case!(root_reasoning_denied, 0, "reasoning", "denied");
    case!(root_reasoning_detached, 0, "reasoning", "detached");
    case!(root_reasoning_stale, 0, "reasoning", "stale");
    case!(
        root_reasoning_wrong_profile,
        0,
        "reasoning",
        "wrong_profile"
    );
    case!(root_reasoning_generation, 0, "reasoning", "generation");
    case!(root_reasoning_revision, 0, "reasoning", "revision");
    case!(root_reasoning_bad_payload, 0, "reasoning", "bad_payload");
    case!(root_reasoning_no_id, 0, "reasoning", "no_id");
    case!(root_reasoning_revoked, 0, "reasoning", "revoked");
    case!(root_workspace_denied, 0, "workspace", "denied");
    case!(root_workspace_detached, 0, "workspace", "detached");
    case!(root_workspace_stale, 0, "workspace", "stale");
    case!(
        root_workspace_wrong_profile,
        0,
        "workspace",
        "wrong_profile"
    );
    case!(root_workspace_generation, 0, "workspace", "generation");
    case!(root_workspace_revision, 0, "workspace", "revision");
    case!(root_workspace_bad_payload, 0, "workspace", "bad_payload");
    case!(root_workspace_no_id, 0, "workspace", "no_id");
    case!(root_workspace_revoked, 0, "workspace", "revoked");
    case!(root_edit_policy_denied, 0, "edit_policy", "denied");
    case!(root_edit_policy_detached, 0, "edit_policy", "detached");
    case!(root_edit_policy_stale, 0, "edit_policy", "stale");
    case!(
        root_edit_policy_wrong_profile,
        0,
        "edit_policy",
        "wrong_profile"
    );
    case!(root_edit_policy_generation, 0, "edit_policy", "generation");
    case!(root_edit_policy_revision, 0, "edit_policy", "revision");
    case!(
        root_edit_policy_bad_payload,
        0,
        "edit_policy",
        "bad_payload"
    );
    case!(root_edit_policy_no_id, 0, "edit_policy", "no_id");
    case!(root_edit_policy_revoked, 0, "edit_policy", "revoked");
    case!(root_editor_mcp_denied, 0, "editor_mcp", "denied");
    case!(root_editor_mcp_detached, 0, "editor_mcp", "detached");
    case!(root_editor_mcp_stale, 0, "editor_mcp", "stale");
    case!(
        root_editor_mcp_wrong_profile,
        0,
        "editor_mcp",
        "wrong_profile"
    );
    case!(root_editor_mcp_generation, 0, "editor_mcp", "generation");
    case!(root_editor_mcp_revision, 0, "editor_mcp", "revision");
    case!(root_editor_mcp_bad_payload, 0, "editor_mcp", "bad_payload");
    case!(root_editor_mcp_no_id, 0, "editor_mcp", "no_id");
    case!(root_editor_mcp_revoked, 0, "editor_mcp", "revoked");
    case!(child_model_denied, 1, "model", "denied");
    case!(child_model_detached, 1, "model", "detached");
    case!(child_model_stale, 1, "model", "stale");
    case!(child_model_wrong_profile, 1, "model", "wrong_profile");
    case!(child_model_generation, 1, "model", "generation");
    case!(child_model_revision, 1, "model", "revision");
    case!(child_model_bad_payload, 1, "model", "bad_payload");
    case!(child_model_no_id, 1, "model", "no_id");
    case!(child_model_revoked, 1, "model", "revoked");
    case!(child_reasoning_denied, 1, "reasoning", "denied");
    case!(child_reasoning_detached, 1, "reasoning", "detached");
    case!(child_reasoning_stale, 1, "reasoning", "stale");
    case!(
        child_reasoning_wrong_profile,
        1,
        "reasoning",
        "wrong_profile"
    );
    case!(child_reasoning_generation, 1, "reasoning", "generation");
    case!(child_reasoning_revision, 1, "reasoning", "revision");
    case!(child_reasoning_bad_payload, 1, "reasoning", "bad_payload");
    case!(child_reasoning_no_id, 1, "reasoning", "no_id");
    case!(child_reasoning_revoked, 1, "reasoning", "revoked");
    case!(child_workspace_denied, 1, "workspace", "denied");
    case!(child_workspace_detached, 1, "workspace", "detached");
    case!(child_workspace_stale, 1, "workspace", "stale");
    case!(
        child_workspace_wrong_profile,
        1,
        "workspace",
        "wrong_profile"
    );
    case!(child_workspace_generation, 1, "workspace", "generation");
    case!(child_workspace_revision, 1, "workspace", "revision");
    case!(child_workspace_bad_payload, 1, "workspace", "bad_payload");
    case!(child_workspace_no_id, 1, "workspace", "no_id");
    case!(child_workspace_revoked, 1, "workspace", "revoked");
    case!(child_edit_policy_denied, 1, "edit_policy", "denied");
    case!(child_edit_policy_detached, 1, "edit_policy", "detached");
    case!(child_edit_policy_stale, 1, "edit_policy", "stale");
    case!(
        child_edit_policy_wrong_profile,
        1,
        "edit_policy",
        "wrong_profile"
    );
    case!(child_edit_policy_generation, 1, "edit_policy", "generation");
    case!(child_edit_policy_revision, 1, "edit_policy", "revision");
    case!(
        child_edit_policy_bad_payload,
        1,
        "edit_policy",
        "bad_payload"
    );
    case!(child_edit_policy_no_id, 1, "edit_policy", "no_id");
    case!(child_edit_policy_revoked, 1, "edit_policy", "revoked");
    case!(child_editor_mcp_denied, 1, "editor_mcp", "denied");
    case!(child_editor_mcp_detached, 1, "editor_mcp", "detached");
    case!(child_editor_mcp_stale, 1, "editor_mcp", "stale");
    case!(
        child_editor_mcp_wrong_profile,
        1,
        "editor_mcp",
        "wrong_profile"
    );
    case!(child_editor_mcp_generation, 1, "editor_mcp", "generation");
    case!(child_editor_mcp_revision, 1, "editor_mcp", "revision");
    case!(child_editor_mcp_bad_payload, 1, "editor_mcp", "bad_payload");
    case!(child_editor_mcp_no_id, 1, "editor_mcp", "no_id");
    case!(child_editor_mcp_revoked, 1, "editor_mcp", "revoked");
    case!(grandchild_model_denied, 2, "model", "denied");
    case!(grandchild_model_detached, 2, "model", "detached");
    case!(grandchild_model_stale, 2, "model", "stale");
    case!(grandchild_model_wrong_profile, 2, "model", "wrong_profile");
    case!(grandchild_model_generation, 2, "model", "generation");
    case!(grandchild_model_revision, 2, "model", "revision");
    case!(grandchild_model_bad_payload, 2, "model", "bad_payload");
    case!(grandchild_model_no_id, 2, "model", "no_id");
    case!(grandchild_model_revoked, 2, "model", "revoked");
    case!(grandchild_reasoning_denied, 2, "reasoning", "denied");
    case!(grandchild_reasoning_detached, 2, "reasoning", "detached");
    case!(grandchild_reasoning_stale, 2, "reasoning", "stale");
    case!(
        grandchild_reasoning_wrong_profile,
        2,
        "reasoning",
        "wrong_profile"
    );
    case!(
        grandchild_reasoning_generation,
        2,
        "reasoning",
        "generation"
    );
    case!(grandchild_reasoning_revision, 2, "reasoning", "revision");
    case!(
        grandchild_reasoning_bad_payload,
        2,
        "reasoning",
        "bad_payload"
    );
    case!(grandchild_reasoning_no_id, 2, "reasoning", "no_id");
    case!(grandchild_reasoning_revoked, 2, "reasoning", "revoked");
    case!(grandchild_workspace_denied, 2, "workspace", "denied");
    case!(grandchild_workspace_detached, 2, "workspace", "detached");
    case!(grandchild_workspace_stale, 2, "workspace", "stale");
    case!(
        grandchild_workspace_wrong_profile,
        2,
        "workspace",
        "wrong_profile"
    );
    case!(
        grandchild_workspace_generation,
        2,
        "workspace",
        "generation"
    );
    case!(grandchild_workspace_revision, 2, "workspace", "revision");
    case!(
        grandchild_workspace_bad_payload,
        2,
        "workspace",
        "bad_payload"
    );
    case!(grandchild_workspace_no_id, 2, "workspace", "no_id");
    case!(grandchild_workspace_revoked, 2, "workspace", "revoked");
    case!(grandchild_edit_policy_denied, 2, "edit_policy", "denied");
    case!(
        grandchild_edit_policy_detached,
        2,
        "edit_policy",
        "detached"
    );
    case!(grandchild_edit_policy_stale, 2, "edit_policy", "stale");
    case!(
        grandchild_edit_policy_wrong_profile,
        2,
        "edit_policy",
        "wrong_profile"
    );
    case!(
        grandchild_edit_policy_generation,
        2,
        "edit_policy",
        "generation"
    );
    case!(
        grandchild_edit_policy_revision,
        2,
        "edit_policy",
        "revision"
    );
    case!(
        grandchild_edit_policy_bad_payload,
        2,
        "edit_policy",
        "bad_payload"
    );
    case!(grandchild_edit_policy_no_id, 2, "edit_policy", "no_id");
    case!(grandchild_edit_policy_revoked, 2, "edit_policy", "revoked");
    case!(grandchild_editor_mcp_denied, 2, "editor_mcp", "denied");
    case!(grandchild_editor_mcp_detached, 2, "editor_mcp", "detached");
    case!(grandchild_editor_mcp_stale, 2, "editor_mcp", "stale");
    case!(
        grandchild_editor_mcp_wrong_profile,
        2,
        "editor_mcp",
        "wrong_profile"
    );
    case!(
        grandchild_editor_mcp_generation,
        2,
        "editor_mcp",
        "generation"
    );
    case!(grandchild_editor_mcp_revision, 2, "editor_mcp", "revision");
    case!(
        grandchild_editor_mcp_bad_payload,
        2,
        "editor_mcp",
        "bad_payload"
    );
    case!(grandchild_editor_mcp_no_id, 2, "editor_mcp", "no_id");
    case!(grandchild_editor_mcp_revoked, 2, "editor_mcp", "revoked");
}
