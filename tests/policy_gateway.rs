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

use client::*;
mod rpc_policy {
    use super::*;
    fn check(depth: usize, op: &str, kind: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner::default();
        let mut t = link();
        if kind != "detached" {
            let hello = rpc(
                &mut t,
                &mut Host::default(),
                "session.resume",
                json!({"session_id":root()}),
            );
            assert!(hello.get("result").is_some(), "{hello}")
        }
        let mut p = standard(op);
        let original = stored(&db);
        let expected = match kind {
            "accepted" => "",
            "detached" | "wrong_profile" => "permission_denied",
            "revoked" => {
                h.revoked = true;
                "permission_denied"
            }
            "denied" => {
                h.deny = Some(1);
                "permission_denied"
            }
            "second_check" => {
                h.deny = Some(2);
                "permission_denied"
            }
            "missing" => {
                p["expected_generation"] = Value::Null;
                "invalid_params"
            }
            "conflict" => {
                p["expected_revision"] = json!(3);
                "revision_conflict"
            }
            "stale" => {
                p["expected_generation"] = json!(3);
                "stale_generation"
            }
            "epoch" => "stale_epoch",
            "stray" => {
                p["extra"] = json!(true);
                "invalid_params"
            }
            "invalid_payload" => {
                p["payload"] = json!({});
                "invalid_params"
            }
            "private_extra" => {
                p["payload"]["credential_ref"] = json!("fake");
                "invalid_params"
            }
            _ => {
                admit(&db, &target, "started", Some(1));
                "session_busy"
            }
        };
        let mut wrapper = WithPolicy {
            host: &mut h,
            runtime: &repo,
            profile: if kind == "wrong_profile" {
                "other"
            } else {
                "work"
            },
            epoch: if kind == "epoch" { 3 } else { 4 },
        };
        let answer = rpc(&mut t, &mut wrapper, "session.mutate", p.clone());
        if expected.is_empty() {
            let r = &answer["result"];
            assert_eq!(r["session_id"], root(), "{answer}");
            assert_eq!(r["operation"], op);
            assert_eq!(r["revision"], 1);
            assert_eq!(r["execution_generation"], 1);
            let repeat = rpc(&mut t, &mut wrapper, "session.mutate", p);
            assert_eq!(repeat, answer);
            assert_eq!(h.times("bind"), 1);
            assert_eq!(h.events.iter().filter(|&&s| s == "update").count(), 1);
            assert_eq!(h.events.iter().filter(|&&s| s == "schedule").count(), 2);
            assert_eq!(h.published, stored(&db));
        } else {
            assert_eq!(answer["error"]["message"], expected, "{answer}");
            assert_eq!(stored(&db), original);
            assert_eq!(h.times("bind"), usize::from(kind == "second_check"));
            assert_eq!(
                h.events,
                if kind == "second_check" {
                    vec!["release"]
                } else {
                    vec![]
                }
            );
            assert!(h.installed.is_none())
        }
        assert_eq!(
            repo.has_mutation_receipt("owner", &root(), "copy").unwrap(),
            expected.is_empty()
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_accepted, 0, "model", "accepted");
    case!(root_model_detached, 0, "model", "detached");
    case!(root_model_revoked, 0, "model", "revoked");
    case!(root_model_denied, 0, "model", "denied");
    case!(root_model_second_check, 0, "model", "second_check");
    case!(root_model_missing, 0, "model", "missing");
    case!(root_model_conflict, 0, "model", "conflict");
    case!(root_model_stale, 0, "model", "stale");
    case!(root_model_epoch, 0, "model", "epoch");
    case!(root_model_wrong_profile, 0, "model", "wrong_profile");
    case!(root_model_stray, 0, "model", "stray");
    case!(root_model_invalid_payload, 0, "model", "invalid_payload");
    case!(root_model_private_extra, 0, "model", "private_extra");
    case!(root_model_busy, 0, "model", "busy");
    case!(root_reasoning_accepted, 0, "reasoning", "accepted");
    case!(root_reasoning_detached, 0, "reasoning", "detached");
    case!(root_reasoning_revoked, 0, "reasoning", "revoked");
    case!(root_reasoning_denied, 0, "reasoning", "denied");
    case!(root_reasoning_second_check, 0, "reasoning", "second_check");
    case!(root_reasoning_missing, 0, "reasoning", "missing");
    case!(root_reasoning_conflict, 0, "reasoning", "conflict");
    case!(root_reasoning_stale, 0, "reasoning", "stale");
    case!(root_reasoning_epoch, 0, "reasoning", "epoch");
    case!(
        root_reasoning_wrong_profile,
        0,
        "reasoning",
        "wrong_profile"
    );
    case!(root_reasoning_stray, 0, "reasoning", "stray");
    case!(
        root_reasoning_invalid_payload,
        0,
        "reasoning",
        "invalid_payload"
    );
    case!(
        root_reasoning_private_extra,
        0,
        "reasoning",
        "private_extra"
    );
    case!(root_reasoning_busy, 0, "reasoning", "busy");
    case!(root_workspace_accepted, 0, "workspace", "accepted");
    case!(root_workspace_detached, 0, "workspace", "detached");
    case!(root_workspace_revoked, 0, "workspace", "revoked");
    case!(root_workspace_denied, 0, "workspace", "denied");
    case!(root_workspace_second_check, 0, "workspace", "second_check");
    case!(root_workspace_missing, 0, "workspace", "missing");
    case!(root_workspace_conflict, 0, "workspace", "conflict");
    case!(root_workspace_stale, 0, "workspace", "stale");
    case!(root_workspace_epoch, 0, "workspace", "epoch");
    case!(
        root_workspace_wrong_profile,
        0,
        "workspace",
        "wrong_profile"
    );
    case!(root_workspace_stray, 0, "workspace", "stray");
    case!(
        root_workspace_invalid_payload,
        0,
        "workspace",
        "invalid_payload"
    );
    case!(
        root_workspace_private_extra,
        0,
        "workspace",
        "private_extra"
    );
    case!(root_workspace_busy, 0, "workspace", "busy");
    case!(root_edit_policy_accepted, 0, "edit_policy", "accepted");
    case!(root_edit_policy_detached, 0, "edit_policy", "detached");
    case!(root_edit_policy_revoked, 0, "edit_policy", "revoked");
    case!(root_edit_policy_denied, 0, "edit_policy", "denied");
    case!(
        root_edit_policy_second_check,
        0,
        "edit_policy",
        "second_check"
    );
    case!(root_edit_policy_missing, 0, "edit_policy", "missing");
    case!(root_edit_policy_conflict, 0, "edit_policy", "conflict");
    case!(root_edit_policy_stale, 0, "edit_policy", "stale");
    case!(root_edit_policy_epoch, 0, "edit_policy", "epoch");
    case!(
        root_edit_policy_wrong_profile,
        0,
        "edit_policy",
        "wrong_profile"
    );
    case!(root_edit_policy_stray, 0, "edit_policy", "stray");
    case!(
        root_edit_policy_invalid_payload,
        0,
        "edit_policy",
        "invalid_payload"
    );
    case!(
        root_edit_policy_private_extra,
        0,
        "edit_policy",
        "private_extra"
    );
    case!(root_edit_policy_busy, 0, "edit_policy", "busy");
    case!(root_editor_mcp_accepted, 0, "editor_mcp", "accepted");
    case!(root_editor_mcp_detached, 0, "editor_mcp", "detached");
    case!(root_editor_mcp_revoked, 0, "editor_mcp", "revoked");
    case!(root_editor_mcp_denied, 0, "editor_mcp", "denied");
    case!(
        root_editor_mcp_second_check,
        0,
        "editor_mcp",
        "second_check"
    );
    case!(root_editor_mcp_missing, 0, "editor_mcp", "missing");
    case!(root_editor_mcp_conflict, 0, "editor_mcp", "conflict");
    case!(root_editor_mcp_stale, 0, "editor_mcp", "stale");
    case!(root_editor_mcp_epoch, 0, "editor_mcp", "epoch");
    case!(
        root_editor_mcp_wrong_profile,
        0,
        "editor_mcp",
        "wrong_profile"
    );
    case!(root_editor_mcp_stray, 0, "editor_mcp", "stray");
    case!(
        root_editor_mcp_invalid_payload,
        0,
        "editor_mcp",
        "invalid_payload"
    );
    case!(
        root_editor_mcp_private_extra,
        0,
        "editor_mcp",
        "private_extra"
    );
    case!(root_editor_mcp_busy, 0, "editor_mcp", "busy");
    case!(child_model_accepted, 1, "model", "accepted");
    case!(child_model_detached, 1, "model", "detached");
    case!(child_model_revoked, 1, "model", "revoked");
    case!(child_model_denied, 1, "model", "denied");
    case!(child_model_second_check, 1, "model", "second_check");
    case!(child_model_missing, 1, "model", "missing");
    case!(child_model_conflict, 1, "model", "conflict");
    case!(child_model_stale, 1, "model", "stale");
    case!(child_model_epoch, 1, "model", "epoch");
    case!(child_model_wrong_profile, 1, "model", "wrong_profile");
    case!(child_model_stray, 1, "model", "stray");
    case!(child_model_invalid_payload, 1, "model", "invalid_payload");
    case!(child_model_private_extra, 1, "model", "private_extra");
    case!(child_model_busy, 1, "model", "busy");
    case!(child_reasoning_accepted, 1, "reasoning", "accepted");
    case!(child_reasoning_detached, 1, "reasoning", "detached");
    case!(child_reasoning_revoked, 1, "reasoning", "revoked");
    case!(child_reasoning_denied, 1, "reasoning", "denied");
    case!(child_reasoning_second_check, 1, "reasoning", "second_check");
    case!(child_reasoning_missing, 1, "reasoning", "missing");
    case!(child_reasoning_conflict, 1, "reasoning", "conflict");
    case!(child_reasoning_stale, 1, "reasoning", "stale");
    case!(child_reasoning_epoch, 1, "reasoning", "epoch");
    case!(
        child_reasoning_wrong_profile,
        1,
        "reasoning",
        "wrong_profile"
    );
    case!(child_reasoning_stray, 1, "reasoning", "stray");
    case!(
        child_reasoning_invalid_payload,
        1,
        "reasoning",
        "invalid_payload"
    );
    case!(
        child_reasoning_private_extra,
        1,
        "reasoning",
        "private_extra"
    );
    case!(child_reasoning_busy, 1, "reasoning", "busy");
    case!(child_workspace_accepted, 1, "workspace", "accepted");
    case!(child_workspace_detached, 1, "workspace", "detached");
    case!(child_workspace_revoked, 1, "workspace", "revoked");
    case!(child_workspace_denied, 1, "workspace", "denied");
    case!(child_workspace_second_check, 1, "workspace", "second_check");
    case!(child_workspace_missing, 1, "workspace", "missing");
    case!(child_workspace_conflict, 1, "workspace", "conflict");
    case!(child_workspace_stale, 1, "workspace", "stale");
    case!(child_workspace_epoch, 1, "workspace", "epoch");
    case!(
        child_workspace_wrong_profile,
        1,
        "workspace",
        "wrong_profile"
    );
    case!(child_workspace_stray, 1, "workspace", "stray");
    case!(
        child_workspace_invalid_payload,
        1,
        "workspace",
        "invalid_payload"
    );
    case!(
        child_workspace_private_extra,
        1,
        "workspace",
        "private_extra"
    );
    case!(child_workspace_busy, 1, "workspace", "busy");
    case!(child_edit_policy_accepted, 1, "edit_policy", "accepted");
    case!(child_edit_policy_detached, 1, "edit_policy", "detached");
    case!(child_edit_policy_revoked, 1, "edit_policy", "revoked");
    case!(child_edit_policy_denied, 1, "edit_policy", "denied");
    case!(
        child_edit_policy_second_check,
        1,
        "edit_policy",
        "second_check"
    );
    case!(child_edit_policy_missing, 1, "edit_policy", "missing");
    case!(child_edit_policy_conflict, 1, "edit_policy", "conflict");
    case!(child_edit_policy_stale, 1, "edit_policy", "stale");
    case!(child_edit_policy_epoch, 1, "edit_policy", "epoch");
    case!(
        child_edit_policy_wrong_profile,
        1,
        "edit_policy",
        "wrong_profile"
    );
    case!(child_edit_policy_stray, 1, "edit_policy", "stray");
    case!(
        child_edit_policy_invalid_payload,
        1,
        "edit_policy",
        "invalid_payload"
    );
    case!(
        child_edit_policy_private_extra,
        1,
        "edit_policy",
        "private_extra"
    );
    case!(child_edit_policy_busy, 1, "edit_policy", "busy");
    case!(child_editor_mcp_accepted, 1, "editor_mcp", "accepted");
    case!(child_editor_mcp_detached, 1, "editor_mcp", "detached");
    case!(child_editor_mcp_revoked, 1, "editor_mcp", "revoked");
    case!(child_editor_mcp_denied, 1, "editor_mcp", "denied");
    case!(
        child_editor_mcp_second_check,
        1,
        "editor_mcp",
        "second_check"
    );
    case!(child_editor_mcp_missing, 1, "editor_mcp", "missing");
    case!(child_editor_mcp_conflict, 1, "editor_mcp", "conflict");
    case!(child_editor_mcp_stale, 1, "editor_mcp", "stale");
    case!(child_editor_mcp_epoch, 1, "editor_mcp", "epoch");
    case!(
        child_editor_mcp_wrong_profile,
        1,
        "editor_mcp",
        "wrong_profile"
    );
    case!(child_editor_mcp_stray, 1, "editor_mcp", "stray");
    case!(
        child_editor_mcp_invalid_payload,
        1,
        "editor_mcp",
        "invalid_payload"
    );
    case!(
        child_editor_mcp_private_extra,
        1,
        "editor_mcp",
        "private_extra"
    );
    case!(child_editor_mcp_busy, 1, "editor_mcp", "busy");
    case!(grandchild_model_accepted, 2, "model", "accepted");
    case!(grandchild_model_detached, 2, "model", "detached");
    case!(grandchild_model_revoked, 2, "model", "revoked");
    case!(grandchild_model_denied, 2, "model", "denied");
    case!(grandchild_model_second_check, 2, "model", "second_check");
    case!(grandchild_model_missing, 2, "model", "missing");
    case!(grandchild_model_conflict, 2, "model", "conflict");
    case!(grandchild_model_stale, 2, "model", "stale");
    case!(grandchild_model_epoch, 2, "model", "epoch");
    case!(grandchild_model_wrong_profile, 2, "model", "wrong_profile");
    case!(grandchild_model_stray, 2, "model", "stray");
    case!(
        grandchild_model_invalid_payload,
        2,
        "model",
        "invalid_payload"
    );
    case!(grandchild_model_private_extra, 2, "model", "private_extra");
    case!(grandchild_model_busy, 2, "model", "busy");
    case!(grandchild_reasoning_accepted, 2, "reasoning", "accepted");
    case!(grandchild_reasoning_detached, 2, "reasoning", "detached");
    case!(grandchild_reasoning_revoked, 2, "reasoning", "revoked");
    case!(grandchild_reasoning_denied, 2, "reasoning", "denied");
    case!(
        grandchild_reasoning_second_check,
        2,
        "reasoning",
        "second_check"
    );
    case!(grandchild_reasoning_missing, 2, "reasoning", "missing");
    case!(grandchild_reasoning_conflict, 2, "reasoning", "conflict");
    case!(grandchild_reasoning_stale, 2, "reasoning", "stale");
    case!(grandchild_reasoning_epoch, 2, "reasoning", "epoch");
    case!(
        grandchild_reasoning_wrong_profile,
        2,
        "reasoning",
        "wrong_profile"
    );
    case!(grandchild_reasoning_stray, 2, "reasoning", "stray");
    case!(
        grandchild_reasoning_invalid_payload,
        2,
        "reasoning",
        "invalid_payload"
    );
    case!(
        grandchild_reasoning_private_extra,
        2,
        "reasoning",
        "private_extra"
    );
    case!(grandchild_reasoning_busy, 2, "reasoning", "busy");
    case!(grandchild_workspace_accepted, 2, "workspace", "accepted");
    case!(grandchild_workspace_detached, 2, "workspace", "detached");
    case!(grandchild_workspace_revoked, 2, "workspace", "revoked");
    case!(grandchild_workspace_denied, 2, "workspace", "denied");
    case!(
        grandchild_workspace_second_check,
        2,
        "workspace",
        "second_check"
    );
    case!(grandchild_workspace_missing, 2, "workspace", "missing");
    case!(grandchild_workspace_conflict, 2, "workspace", "conflict");
    case!(grandchild_workspace_stale, 2, "workspace", "stale");
    case!(grandchild_workspace_epoch, 2, "workspace", "epoch");
    case!(
        grandchild_workspace_wrong_profile,
        2,
        "workspace",
        "wrong_profile"
    );
    case!(grandchild_workspace_stray, 2, "workspace", "stray");
    case!(
        grandchild_workspace_invalid_payload,
        2,
        "workspace",
        "invalid_payload"
    );
    case!(
        grandchild_workspace_private_extra,
        2,
        "workspace",
        "private_extra"
    );
    case!(grandchild_workspace_busy, 2, "workspace", "busy");
    case!(
        grandchild_edit_policy_accepted,
        2,
        "edit_policy",
        "accepted"
    );
    case!(
        grandchild_edit_policy_detached,
        2,
        "edit_policy",
        "detached"
    );
    case!(grandchild_edit_policy_revoked, 2, "edit_policy", "revoked");
    case!(grandchild_edit_policy_denied, 2, "edit_policy", "denied");
    case!(
        grandchild_edit_policy_second_check,
        2,
        "edit_policy",
        "second_check"
    );
    case!(grandchild_edit_policy_missing, 2, "edit_policy", "missing");
    case!(
        grandchild_edit_policy_conflict,
        2,
        "edit_policy",
        "conflict"
    );
    case!(grandchild_edit_policy_stale, 2, "edit_policy", "stale");
    case!(grandchild_edit_policy_epoch, 2, "edit_policy", "epoch");
    case!(
        grandchild_edit_policy_wrong_profile,
        2,
        "edit_policy",
        "wrong_profile"
    );
    case!(grandchild_edit_policy_stray, 2, "edit_policy", "stray");
    case!(
        grandchild_edit_policy_invalid_payload,
        2,
        "edit_policy",
        "invalid_payload"
    );
    case!(
        grandchild_edit_policy_private_extra,
        2,
        "edit_policy",
        "private_extra"
    );
    case!(grandchild_edit_policy_busy, 2, "edit_policy", "busy");
    case!(grandchild_editor_mcp_accepted, 2, "editor_mcp", "accepted");
    case!(grandchild_editor_mcp_detached, 2, "editor_mcp", "detached");
    case!(grandchild_editor_mcp_revoked, 2, "editor_mcp", "revoked");
    case!(grandchild_editor_mcp_denied, 2, "editor_mcp", "denied");
    case!(
        grandchild_editor_mcp_second_check,
        2,
        "editor_mcp",
        "second_check"
    );
    case!(grandchild_editor_mcp_missing, 2, "editor_mcp", "missing");
    case!(grandchild_editor_mcp_conflict, 2, "editor_mcp", "conflict");
    case!(grandchild_editor_mcp_stale, 2, "editor_mcp", "stale");
    case!(grandchild_editor_mcp_epoch, 2, "editor_mcp", "epoch");
    case!(
        grandchild_editor_mcp_wrong_profile,
        2,
        "editor_mcp",
        "wrong_profile"
    );
    case!(grandchild_editor_mcp_stray, 2, "editor_mcp", "stray");
    case!(
        grandchild_editor_mcp_invalid_payload,
        2,
        "editor_mcp",
        "invalid_payload"
    );
    case!(
        grandchild_editor_mcp_private_extra,
        2,
        "editor_mcp",
        "private_extra"
    );
    case!(grandchild_editor_mcp_busy, 2, "editor_mcp", "busy");
}
mod edit {
    use super::*;
    fn check(source: &str, previous: &str, next: &str) {
        let (db, repo, _) = ready(1, source, false);
        let mut h = Owner::default();
        let mut state = reset::saved(&db);
        state["policy"]["edit_approval_policy"] = json!(previous);
        reset::save(&db, &state);
        let p = command("edit_policy", json!({"policy":next}));
        let outcome = run(&repo, &mut h, &p);
        if source != "acp" {
            assert_eq!(outcome.unwrap_err().reason, "invalid_params")
        } else if previous == next {
            assert_eq!(outcome.unwrap()["status"], "noop");
            assert_eq!(h.times("bind"), 0)
        } else {
            assert_eq!(outcome.unwrap()["edit_approval_policy"], next);
            assert_eq!(h.events, ["commit", "retain", "schedule", "info", "update"]);
            assert_eq!(stored(&db)["edit_approval_policy"], next)
        }
        let changed = source == "acp" && previous != next;
        assert_eq!(
            repo.has_mutation_receipt("owner", &root(), "copy").unwrap(),
            changed
        );
        if !changed {
            assert_eq!(reset::saved(&db), state)
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(gui_session_ask, "gui", "session", "ask");
    case!(
        gui_session_workspace_session,
        "gui",
        "session",
        "workspace_session"
    );
    case!(gui_session_session, "gui", "session", "session");
    case!(gui_ask_ask, "gui", "ask", "ask");
    case!(gui_ask_workspace_session, "gui", "ask", "workspace_session");
    case!(gui_ask_session, "gui", "ask", "session");
    case!(gui_workspace_session_ask, "gui", "workspace_session", "ask");
    case!(
        gui_workspace_session_workspace_session,
        "gui",
        "workspace_session",
        "workspace_session"
    );
    case!(
        gui_workspace_session_session,
        "gui",
        "workspace_session",
        "session"
    );
    case!(cli_session_ask, "cli", "session", "ask");
    case!(
        cli_session_workspace_session,
        "cli",
        "session",
        "workspace_session"
    );
    case!(cli_session_session, "cli", "session", "session");
    case!(cli_ask_ask, "cli", "ask", "ask");
    case!(cli_ask_workspace_session, "cli", "ask", "workspace_session");
    case!(cli_ask_session, "cli", "ask", "session");
    case!(cli_workspace_session_ask, "cli", "workspace_session", "ask");
    case!(
        cli_workspace_session_workspace_session,
        "cli",
        "workspace_session",
        "workspace_session"
    );
    case!(
        cli_workspace_session_session,
        "cli",
        "workspace_session",
        "session"
    );
    case!(acp_session_ask, "acp", "session", "ask");
    case!(
        acp_session_workspace_session,
        "acp",
        "session",
        "workspace_session"
    );
    case!(acp_session_session, "acp", "session", "session");
    case!(acp_ask_ask, "acp", "ask", "ask");
    case!(acp_ask_workspace_session, "acp", "ask", "workspace_session");
    case!(acp_ask_session, "acp", "ask", "session");
    case!(acp_workspace_session_ask, "acp", "workspace_session", "ask");
    case!(
        acp_workspace_session_workspace_session,
        "acp",
        "workspace_session",
        "workspace_session"
    );
    case!(
        acp_workspace_session_session,
        "acp",
        "workspace_session",
        "session"
    );
    case!(tui_session_ask, "tui", "session", "ask");
    case!(
        tui_session_workspace_session,
        "tui",
        "session",
        "workspace_session"
    );
    case!(tui_session_session, "tui", "session", "session");
    case!(tui_ask_ask, "tui", "ask", "ask");
    case!(tui_ask_workspace_session, "tui", "ask", "workspace_session");
    case!(tui_ask_session, "tui", "ask", "session");
    case!(tui_workspace_session_ask, "tui", "workspace_session", "ask");
    case!(
        tui_workspace_session_workspace_session,
        "tui",
        "workspace_session",
        "workspace_session"
    );
    case!(
        tui_workspace_session_session,
        "tui",
        "workspace_session",
        "session"
    );
    case!(tool_session_ask, "tool", "session", "ask");
    case!(
        tool_session_workspace_session,
        "tool",
        "session",
        "workspace_session"
    );
    case!(tool_session_session, "tool", "session", "session");
    case!(tool_ask_ask, "tool", "ask", "ask");
    case!(
        tool_ask_workspace_session,
        "tool",
        "ask",
        "workspace_session"
    );
    case!(tool_ask_session, "tool", "ask", "session");
    case!(
        tool_workspace_session_ask,
        "tool",
        "workspace_session",
        "ask"
    );
    case!(
        tool_workspace_session_workspace_session,
        "tool",
        "workspace_session",
        "workspace_session"
    );
    case!(
        tool_workspace_session_session,
        "tool",
        "workspace_session",
        "session"
    );
    case!(oneshot_session_ask, "oneshot", "session", "ask");
    case!(
        oneshot_session_workspace_session,
        "oneshot",
        "session",
        "workspace_session"
    );
    case!(oneshot_session_session, "oneshot", "session", "session");
    case!(oneshot_ask_ask, "oneshot", "ask", "ask");
    case!(
        oneshot_ask_workspace_session,
        "oneshot",
        "ask",
        "workspace_session"
    );
    case!(oneshot_ask_session, "oneshot", "ask", "session");
    case!(
        oneshot_workspace_session_ask,
        "oneshot",
        "workspace_session",
        "ask"
    );
    case!(
        oneshot_workspace_session_workspace_session,
        "oneshot",
        "workspace_session",
        "workspace_session"
    );
    case!(
        oneshot_workspace_session_session,
        "oneshot",
        "workspace_session",
        "session"
    );
}
mod workspace {
    use super::*;
    fn check(depth: usize, form: &str, shape: &str) {
        let (db, repo, _) = ready(depth, "tui", true);
        let cwd = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("gateway")
            .canonicalize()
            .unwrap();
        let raw = match form {
            "home" => "~/gateway",
            "relative" => "gateway",
            "normalized" => "tests/../gateway",
            _ => cwd.to_str().unwrap(),
        };
        let branch = matches!(shape, "branch" | "both").then_some("topic");
        let base = matches!(shape, "only_root" | "both").then_some("repo");
        let git = if shape == "empty" {
            (Some(String::new()), Some(String::new()))
        } else {
            (branch.map(str::to_owned), base.map(str::to_owned))
        };
        let mut h = Owner {
            git,
            ..Default::default()
        };
        let r = run(&repo, &mut h, &command("workspace", json!({"cwd":raw}))).unwrap();
        assert_eq!(r["cwd"], json!(cwd));
        assert_eq!(r["branch"], json!(branch));
        assert_eq!(r["git_repo_root"], json!(base));
        let terminal: Value =
            serde_json::from_str(stored(&db)["terminal_json"].as_str().unwrap()).unwrap();
        assert_eq!(terminal, json!({"TERMINAL_CWD":cwd,"KEEP":"yes"}));
        let n:i64=db.query_row("SELECT count(*) FROM sessions WHERE cwd=? AND git_branch IS ? AND git_repo_root IS ? AND git_metadata_generation=1",params![cwd.to_str(),branch,base],|r|r.get(0)).unwrap();
        assert_eq!(n, depth as i64 + 1);
        assert_eq!(
            h.events,
            [
                "commit",
                "terminal",
                "evict",
                "workspace",
                "schedule",
                "info",
                "update"
            ]
        );
        assert_eq!(h.times("probe"), 1);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_home_none, 0, "home", "none");
    case!(root_home_empty, 0, "home", "empty");
    case!(root_home_branch, 0, "home", "branch");
    case!(root_home_only_root, 0, "home", "only_root");
    case!(root_home_both, 0, "home", "both");
    case!(root_relative_none, 0, "relative", "none");
    case!(root_relative_empty, 0, "relative", "empty");
    case!(root_relative_branch, 0, "relative", "branch");
    case!(root_relative_only_root, 0, "relative", "only_root");
    case!(root_relative_both, 0, "relative", "both");
    case!(root_normalized_none, 0, "normalized", "none");
    case!(root_normalized_empty, 0, "normalized", "empty");
    case!(root_normalized_branch, 0, "normalized", "branch");
    case!(root_normalized_only_root, 0, "normalized", "only_root");
    case!(root_normalized_both, 0, "normalized", "both");
    case!(root_absolute_none, 0, "absolute", "none");
    case!(root_absolute_empty, 0, "absolute", "empty");
    case!(root_absolute_branch, 0, "absolute", "branch");
    case!(root_absolute_only_root, 0, "absolute", "only_root");
    case!(root_absolute_both, 0, "absolute", "both");
    case!(child_home_none, 1, "home", "none");
    case!(child_home_empty, 1, "home", "empty");
    case!(child_home_branch, 1, "home", "branch");
    case!(child_home_only_root, 1, "home", "only_root");
    case!(child_home_both, 1, "home", "both");
    case!(child_relative_none, 1, "relative", "none");
    case!(child_relative_empty, 1, "relative", "empty");
    case!(child_relative_branch, 1, "relative", "branch");
    case!(child_relative_only_root, 1, "relative", "only_root");
    case!(child_relative_both, 1, "relative", "both");
    case!(child_normalized_none, 1, "normalized", "none");
    case!(child_normalized_empty, 1, "normalized", "empty");
    case!(child_normalized_branch, 1, "normalized", "branch");
    case!(child_normalized_only_root, 1, "normalized", "only_root");
    case!(child_normalized_both, 1, "normalized", "both");
    case!(child_absolute_none, 1, "absolute", "none");
    case!(child_absolute_empty, 1, "absolute", "empty");
    case!(child_absolute_branch, 1, "absolute", "branch");
    case!(child_absolute_only_root, 1, "absolute", "only_root");
    case!(child_absolute_both, 1, "absolute", "both");
    case!(grandchild_home_none, 2, "home", "none");
    case!(grandchild_home_empty, 2, "home", "empty");
    case!(grandchild_home_branch, 2, "home", "branch");
    case!(grandchild_home_only_root, 2, "home", "only_root");
    case!(grandchild_home_both, 2, "home", "both");
    case!(grandchild_relative_none, 2, "relative", "none");
    case!(grandchild_relative_empty, 2, "relative", "empty");
    case!(grandchild_relative_branch, 2, "relative", "branch");
    case!(grandchild_relative_only_root, 2, "relative", "only_root");
    case!(grandchild_relative_both, 2, "relative", "both");
    case!(grandchild_normalized_none, 2, "normalized", "none");
    case!(grandchild_normalized_empty, 2, "normalized", "empty");
    case!(grandchild_normalized_branch, 2, "normalized", "branch");
    case!(
        grandchild_normalized_only_root,
        2,
        "normalized",
        "only_root"
    );
    case!(grandchild_normalized_both, 2, "normalized", "both");
    case!(grandchild_absolute_none, 2, "absolute", "none");
    case!(grandchild_absolute_empty, 2, "absolute", "empty");
    case!(grandchild_absolute_branch, 2, "absolute", "branch");
    case!(grandchild_absolute_only_root, 2, "absolute", "only_root");
    case!(grandchild_absolute_both, 2, "absolute", "both");
}
