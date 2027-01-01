#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/reset.rs"]
pub mod reset;
use client::*;
use compaction::*;
mod retry {
    use super::*;
    fn check(depth: usize, safe: bool, kind: &str, shape: &str) {
        let (db, repo, target) = setup(depth, safe, 4);
        let mut h = Engine {
            fail_projection: kind == "projection",
            ..Default::default()
        };
        let mut p = request(if shape == "full" {
            json!({})
        } else {
            json!({"partial":true,"keep_last":2})
        });
        let first = run(&repo, &mut h, &p);
        if kind == "projection" {
            assert_eq!(first.as_ref().unwrap_err().reason, "offline");
            h.fail_projection = false
        } else {
            let reply = first.as_ref().unwrap();
            assert_eq!(reply["revision"], 1);
            assert_eq!(reply["execution_generation"], 1);
            assert_eq!(reply["target_session_id"], target);
            assert_eq!(reply["previous_target_session_id"], target);
            assert_eq!(reply["summary"]["before_tokens"], 96);
            assert_eq!(
                reply["summary"]["after_tokens"],
                if shape == "full" { 12 } else { 48 }
            );
            assert!(reply.get("transcript_token").is_none() && reply.get("messages").is_none())
        }
        let mut expected = vec!["finish", "refresh", "applied", "restore"];
        if !safe {
            expected.push("hook")
        }
        assert_eq!(h.events, expected);
        assert!(repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
        let n = if shape == "full" { 1 } else { 4 };
        assert_eq!(counters(&db, &target), (1, i64::from(depth == 0), 1, 8 + n));
        if depth > 0 {
            assert_eq!(counters(&db, &root()), (1, 1, 0, 1))
        }
        let saved = rows(&db, &target);
        h.events.clear();
        h.action = "fail";
        let error = match kind {
            "revision" => {
                p["expected_revision"] = json!(1);
                "admission_conflict"
            }
            "generation" => {
                p["expected_generation"] = json!(1);
                "admission_conflict"
            }
            "focus" => {
                p["payload"]["focus"] = json!("other");
                "admission_conflict"
            }
            "preview" => {
                p["payload"]["preview"] = json!(true);
                "admission_conflict"
            }
            "partial" => {
                p["payload"]["partial"] = json!(shape == "full");
                if shape == "full" {
                    "admission_conflict"
                } else {
                    "invalid_params"
                }
            }
            "revoked" => {
                h.denied = Some(3);
                "permission_denied"
            }
            "unauthorized" => {
                h.unowned = true;
                "permission_denied"
            }
            "invalid_epoch" => {
                db.execute("UPDATE runtime_epoch SET epoch=5", []).unwrap();
                "stale_epoch"
            }
            "stale" => {
                p["request_id"] = json!("next");
                "revision_conflict"
            }
            "newer" => {
                db.execute(
                    "UPDATE sessions SET runtime_generation=2 WHERE id=?",
                    [root()],
                )
                .unwrap();
                ""
            }
            "drift" => {
                reset::compress(&db, "later");
                ""
            }
            _ => "",
        };
        let retry = run(&repo, &mut h, &p);
        if error.is_empty() {
            let reply = retry.unwrap();
            if let Ok(original) = first {
                assert_eq!(reply, original)
            } else {
                assert_eq!(reply["revision"], 1)
            }
            if matches!(kind, "newer" | "drift") {
                assert!(h.events.is_empty())
            } else {
                assert_eq!(h.events, ["restore"])
            }
        } else {
            assert_eq!(retry.unwrap_err().reason, error);
            assert!(h.events.is_empty())
        }
        assert_eq!(rows(&db, &target), saved);
        assert_eq!(h.estimates.borrow().len(), 2);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_safe_repeat_full, 0, true, "repeat", "full");
    case!(root_safe_repeat_tail, 0, true, "repeat", "tail");
    case!(root_safe_stale_full, 0, true, "stale", "full");
    case!(root_safe_stale_tail, 0, true, "stale", "tail");
    case!(root_safe_newer_full, 0, true, "newer", "full");
    case!(root_safe_newer_tail, 0, true, "newer", "tail");
    case!(root_safe_projection_full, 0, true, "projection", "full");
    case!(root_safe_projection_tail, 0, true, "projection", "tail");
    case!(root_safe_revoked_full, 0, true, "revoked", "full");
    case!(root_safe_revoked_tail, 0, true, "revoked", "tail");
    case!(root_safe_unauthorized_full, 0, true, "unauthorized", "full");
    case!(root_safe_unauthorized_tail, 0, true, "unauthorized", "tail");
    case!(root_safe_revision_full, 0, true, "revision", "full");
    case!(root_safe_revision_tail, 0, true, "revision", "tail");
    case!(root_safe_generation_full, 0, true, "generation", "full");
    case!(root_safe_generation_tail, 0, true, "generation", "tail");
    case!(root_safe_focus_full, 0, true, "focus", "full");
    case!(root_safe_focus_tail, 0, true, "focus", "tail");
    case!(root_safe_preview_full, 0, true, "preview", "full");
    case!(root_safe_preview_tail, 0, true, "preview", "tail");
    case!(root_safe_partial_full, 0, true, "partial", "full");
    case!(root_safe_partial_tail, 0, true, "partial", "tail");
    case!(
        root_safe_invalid_epoch_full,
        0,
        true,
        "invalid_epoch",
        "full"
    );
    case!(
        root_safe_invalid_epoch_tail,
        0,
        true,
        "invalid_epoch",
        "tail"
    );
    case!(root_safe_drift_full, 0, true, "drift", "full");
    case!(root_safe_drift_tail, 0, true, "drift", "tail");
    case!(root_regular_repeat_full, 0, false, "repeat", "full");
    case!(root_regular_repeat_tail, 0, false, "repeat", "tail");
    case!(root_regular_stale_full, 0, false, "stale", "full");
    case!(root_regular_stale_tail, 0, false, "stale", "tail");
    case!(root_regular_newer_full, 0, false, "newer", "full");
    case!(root_regular_newer_tail, 0, false, "newer", "tail");
    case!(root_regular_projection_full, 0, false, "projection", "full");
    case!(root_regular_projection_tail, 0, false, "projection", "tail");
    case!(root_regular_revoked_full, 0, false, "revoked", "full");
    case!(root_regular_revoked_tail, 0, false, "revoked", "tail");
    case!(
        root_regular_unauthorized_full,
        0,
        false,
        "unauthorized",
        "full"
    );
    case!(
        root_regular_unauthorized_tail,
        0,
        false,
        "unauthorized",
        "tail"
    );
    case!(root_regular_revision_full, 0, false, "revision", "full");
    case!(root_regular_revision_tail, 0, false, "revision", "tail");
    case!(root_regular_generation_full, 0, false, "generation", "full");
    case!(root_regular_generation_tail, 0, false, "generation", "tail");
    case!(root_regular_focus_full, 0, false, "focus", "full");
    case!(root_regular_focus_tail, 0, false, "focus", "tail");
    case!(root_regular_preview_full, 0, false, "preview", "full");
    case!(root_regular_preview_tail, 0, false, "preview", "tail");
    case!(root_regular_partial_full, 0, false, "partial", "full");
    case!(root_regular_partial_tail, 0, false, "partial", "tail");
    case!(
        root_regular_invalid_epoch_full,
        0,
        false,
        "invalid_epoch",
        "full"
    );
    case!(
        root_regular_invalid_epoch_tail,
        0,
        false,
        "invalid_epoch",
        "tail"
    );
    case!(root_regular_drift_full, 0, false, "drift", "full");
    case!(root_regular_drift_tail, 0, false, "drift", "tail");
    case!(child_safe_repeat_full, 1, true, "repeat", "full");
    case!(child_safe_repeat_tail, 1, true, "repeat", "tail");
    case!(child_safe_stale_full, 1, true, "stale", "full");
    case!(child_safe_stale_tail, 1, true, "stale", "tail");
    case!(child_safe_newer_full, 1, true, "newer", "full");
    case!(child_safe_newer_tail, 1, true, "newer", "tail");
    case!(child_safe_projection_full, 1, true, "projection", "full");
    case!(child_safe_projection_tail, 1, true, "projection", "tail");
    case!(child_safe_revoked_full, 1, true, "revoked", "full");
    case!(child_safe_revoked_tail, 1, true, "revoked", "tail");
    case!(
        child_safe_unauthorized_full,
        1,
        true,
        "unauthorized",
        "full"
    );
    case!(
        child_safe_unauthorized_tail,
        1,
        true,
        "unauthorized",
        "tail"
    );
    case!(child_safe_revision_full, 1, true, "revision", "full");
    case!(child_safe_revision_tail, 1, true, "revision", "tail");
    case!(child_safe_generation_full, 1, true, "generation", "full");
    case!(child_safe_generation_tail, 1, true, "generation", "tail");
    case!(child_safe_focus_full, 1, true, "focus", "full");
    case!(child_safe_focus_tail, 1, true, "focus", "tail");
    case!(child_safe_preview_full, 1, true, "preview", "full");
    case!(child_safe_preview_tail, 1, true, "preview", "tail");
    case!(child_safe_partial_full, 1, true, "partial", "full");
    case!(child_safe_partial_tail, 1, true, "partial", "tail");
    case!(
        child_safe_invalid_epoch_full,
        1,
        true,
        "invalid_epoch",
        "full"
    );
    case!(
        child_safe_invalid_epoch_tail,
        1,
        true,
        "invalid_epoch",
        "tail"
    );
    case!(child_safe_drift_full, 1, true, "drift", "full");
    case!(child_safe_drift_tail, 1, true, "drift", "tail");
    case!(child_regular_repeat_full, 1, false, "repeat", "full");
    case!(child_regular_repeat_tail, 1, false, "repeat", "tail");
    case!(child_regular_stale_full, 1, false, "stale", "full");
    case!(child_regular_stale_tail, 1, false, "stale", "tail");
    case!(child_regular_newer_full, 1, false, "newer", "full");
    case!(child_regular_newer_tail, 1, false, "newer", "tail");
    case!(
        child_regular_projection_full,
        1,
        false,
        "projection",
        "full"
    );
    case!(
        child_regular_projection_tail,
        1,
        false,
        "projection",
        "tail"
    );
    case!(child_regular_revoked_full, 1, false, "revoked", "full");
    case!(child_regular_revoked_tail, 1, false, "revoked", "tail");
    case!(
        child_regular_unauthorized_full,
        1,
        false,
        "unauthorized",
        "full"
    );
    case!(
        child_regular_unauthorized_tail,
        1,
        false,
        "unauthorized",
        "tail"
    );
    case!(child_regular_revision_full, 1, false, "revision", "full");
    case!(child_regular_revision_tail, 1, false, "revision", "tail");
    case!(
        child_regular_generation_full,
        1,
        false,
        "generation",
        "full"
    );
    case!(
        child_regular_generation_tail,
        1,
        false,
        "generation",
        "tail"
    );
    case!(child_regular_focus_full, 1, false, "focus", "full");
    case!(child_regular_focus_tail, 1, false, "focus", "tail");
    case!(child_regular_preview_full, 1, false, "preview", "full");
    case!(child_regular_preview_tail, 1, false, "preview", "tail");
    case!(child_regular_partial_full, 1, false, "partial", "full");
    case!(child_regular_partial_tail, 1, false, "partial", "tail");
    case!(
        child_regular_invalid_epoch_full,
        1,
        false,
        "invalid_epoch",
        "full"
    );
    case!(
        child_regular_invalid_epoch_tail,
        1,
        false,
        "invalid_epoch",
        "tail"
    );
    case!(child_regular_drift_full, 1, false, "drift", "full");
    case!(child_regular_drift_tail, 1, false, "drift", "tail");
    case!(grandchild_safe_repeat_full, 2, true, "repeat", "full");
    case!(grandchild_safe_repeat_tail, 2, true, "repeat", "tail");
    case!(grandchild_safe_stale_full, 2, true, "stale", "full");
    case!(grandchild_safe_stale_tail, 2, true, "stale", "tail");
    case!(grandchild_safe_newer_full, 2, true, "newer", "full");
    case!(grandchild_safe_newer_tail, 2, true, "newer", "tail");
    case!(
        grandchild_safe_projection_full,
        2,
        true,
        "projection",
        "full"
    );
    case!(
        grandchild_safe_projection_tail,
        2,
        true,
        "projection",
        "tail"
    );
    case!(grandchild_safe_revoked_full, 2, true, "revoked", "full");
    case!(grandchild_safe_revoked_tail, 2, true, "revoked", "tail");
    case!(
        grandchild_safe_unauthorized_full,
        2,
        true,
        "unauthorized",
        "full"
    );
    case!(
        grandchild_safe_unauthorized_tail,
        2,
        true,
        "unauthorized",
        "tail"
    );
    case!(grandchild_safe_revision_full, 2, true, "revision", "full");
    case!(grandchild_safe_revision_tail, 2, true, "revision", "tail");
    case!(
        grandchild_safe_generation_full,
        2,
        true,
        "generation",
        "full"
    );
    case!(
        grandchild_safe_generation_tail,
        2,
        true,
        "generation",
        "tail"
    );
    case!(grandchild_safe_focus_full, 2, true, "focus", "full");
    case!(grandchild_safe_focus_tail, 2, true, "focus", "tail");
    case!(grandchild_safe_preview_full, 2, true, "preview", "full");
    case!(grandchild_safe_preview_tail, 2, true, "preview", "tail");
    case!(grandchild_safe_partial_full, 2, true, "partial", "full");
    case!(grandchild_safe_partial_tail, 2, true, "partial", "tail");
    case!(
        grandchild_safe_invalid_epoch_full,
        2,
        true,
        "invalid_epoch",
        "full"
    );
    case!(
        grandchild_safe_invalid_epoch_tail,
        2,
        true,
        "invalid_epoch",
        "tail"
    );
    case!(grandchild_safe_drift_full, 2, true, "drift", "full");
    case!(grandchild_safe_drift_tail, 2, true, "drift", "tail");
    case!(grandchild_regular_repeat_full, 2, false, "repeat", "full");
    case!(grandchild_regular_repeat_tail, 2, false, "repeat", "tail");
    case!(grandchild_regular_stale_full, 2, false, "stale", "full");
    case!(grandchild_regular_stale_tail, 2, false, "stale", "tail");
    case!(grandchild_regular_newer_full, 2, false, "newer", "full");
    case!(grandchild_regular_newer_tail, 2, false, "newer", "tail");
    case!(
        grandchild_regular_projection_full,
        2,
        false,
        "projection",
        "full"
    );
    case!(
        grandchild_regular_projection_tail,
        2,
        false,
        "projection",
        "tail"
    );
    case!(grandchild_regular_revoked_full, 2, false, "revoked", "full");
    case!(grandchild_regular_revoked_tail, 2, false, "revoked", "tail");
    case!(
        grandchild_regular_unauthorized_full,
        2,
        false,
        "unauthorized",
        "full"
    );
    case!(
        grandchild_regular_unauthorized_tail,
        2,
        false,
        "unauthorized",
        "tail"
    );
    case!(
        grandchild_regular_revision_full,
        2,
        false,
        "revision",
        "full"
    );
    case!(
        grandchild_regular_revision_tail,
        2,
        false,
        "revision",
        "tail"
    );
    case!(
        grandchild_regular_generation_full,
        2,
        false,
        "generation",
        "full"
    );
    case!(
        grandchild_regular_generation_tail,
        2,
        false,
        "generation",
        "tail"
    );
    case!(grandchild_regular_focus_full, 2, false, "focus", "full");
    case!(grandchild_regular_focus_tail, 2, false, "focus", "tail");
    case!(grandchild_regular_preview_full, 2, false, "preview", "full");
    case!(grandchild_regular_preview_tail, 2, false, "preview", "tail");
    case!(grandchild_regular_partial_full, 2, false, "partial", "full");
    case!(grandchild_regular_partial_tail, 2, false, "partial", "tail");
    case!(
        grandchild_regular_invalid_epoch_full,
        2,
        false,
        "invalid_epoch",
        "full"
    );
    case!(
        grandchild_regular_invalid_epoch_tail,
        2,
        false,
        "invalid_epoch",
        "tail"
    );
    case!(grandchild_regular_drift_full, 2, false, "drift", "full");
    case!(grandchild_regular_drift_tail, 2, false, "drift", "tail");
}
mod history {
    use super::*;
    fn check(depth: usize, shape: &str, mode: &str) {
        let (db, repo, target) = setup(depth, false, 4);
        let other = match shape {
            "inactive" => json!({"role":"user","active":0,"compacted":0}),
            "compacted" => json!({"role":"assistant","active":0,"compacted":1}),
            "system" => json!({"role":"system"}),
            "data_use" => json!({"role":"user","display_metadata":{"data_use":["internal"]}}),
            _ => json!({"role":"tool","tool_call_id":"tool"}),
        };
        db.execute(
            "UPDATE messages SET body=? WHERE session_id=? AND seq=0",
            params![other.to_string(), target],
        )
        .unwrap();
        let mut h = Engine::default();
        let mut p = request(json!({"partial":mode=="tail","focus":"goal"}));
        let reply = run(&repo, &mut h, &p).unwrap();
        let head = h.head.borrow();
        let visible = matches!(shape, "data_use" | "chat");
        let total = if visible { 8 } else { 7 };
        assert_eq!(reply["summary"]["before_messages"], total);
        assert_eq!(head.len(), if mode == "tail" { total - 4 } else { total });
        if shape == "data_use" {
            assert_eq!(head[0]["data_use"], json!(["internal"]))
        }
        if shape == "chat" {
            assert_eq!(head[0]["tool_call_id"], "tool")
        }
        assert!(head.iter().all(|v| v.get("session_id").is_none()
            && v.get("active").is_none()
            && v["role"] != "system"));
        drop(head);
        if shape == "inactive" {
            assert_eq!(rows(&db, &target)[0]["compacted"], 0)
        }
        let active = live(&db, &target);
        p["request_id"] = json!("second");
        p["payload"] = json!({});
        p["expected_generation"] = json!(1);
        p["expected_revision"] = json!(1);
        let second = run(&repo, &mut h, &p).unwrap();
        assert_eq!(second["execution_generation"], 2);
        assert_eq!(second["revision"], 2);
        assert_eq!(h.head.borrow().len(), active.len());
        assert_eq!(live(&db, &target).len(), 1);
        assert_eq!(rows(&db, &target).len(), 9 + active.len());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_inactive_full, 0, "inactive", "full");
    case!(root_inactive_tail, 0, "inactive", "tail");
    case!(root_compacted_full, 0, "compacted", "full");
    case!(root_compacted_tail, 0, "compacted", "tail");
    case!(root_system_full, 0, "system", "full");
    case!(root_system_tail, 0, "system", "tail");
    case!(root_data_use_full, 0, "data_use", "full");
    case!(root_data_use_tail, 0, "data_use", "tail");
    case!(root_chat_full, 0, "chat", "full");
    case!(root_chat_tail, 0, "chat", "tail");
    case!(child_inactive_full, 1, "inactive", "full");
    case!(child_inactive_tail, 1, "inactive", "tail");
    case!(child_compacted_full, 1, "compacted", "full");
    case!(child_compacted_tail, 1, "compacted", "tail");
    case!(child_system_full, 1, "system", "full");
    case!(child_system_tail, 1, "system", "tail");
    case!(child_data_use_full, 1, "data_use", "full");
    case!(child_data_use_tail, 1, "data_use", "tail");
    case!(child_chat_full, 1, "chat", "full");
    case!(child_chat_tail, 1, "chat", "tail");
    case!(grandchild_inactive_full, 2, "inactive", "full");
    case!(grandchild_inactive_tail, 2, "inactive", "tail");
    case!(grandchild_compacted_full, 2, "compacted", "full");
    case!(grandchild_compacted_tail, 2, "compacted", "tail");
    case!(grandchild_system_full, 2, "system", "full");
    case!(grandchild_system_tail, 2, "system", "tail");
    case!(grandchild_data_use_full, 2, "data_use", "full");
    case!(grandchild_data_use_tail, 2, "data_use", "tail");
    case!(grandchild_chat_full, 2, "chat", "full");
    case!(grandchild_chat_tail, 2, "chat", "tail");
}
