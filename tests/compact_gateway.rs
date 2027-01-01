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
mod transport {
    use super::*;
    fn check(depth: usize, safe: bool, kind: &str) {
        let (db, repo, target) = setup(depth, safe, 4);
        let mut h = Engine::default();
        let mut transport = link();
        if kind != "detached" {
            let hello = rpc(
                &mut transport,
                &mut Host::default(),
                "session.resume",
                json!({"session_id":root()}),
            );
            assert!(hello.get("result").is_some(), "{hello}");
        }
        let mut p = request(json!({"partial":true,"keep_last":2}));
        let before = rows(&db, &target);
        let expected = match kind {
            "apply" => "",
            "preview" => {
                p["payload"]["preview"] = json!(true);
                ""
            }
            "noop" => {
                h.action = "noop";
                ""
            }
            "missing" => {
                p["expected_generation"] = Value::Null;
                "invalid_params"
            }
            "denied" => {
                h.denied = Some(1);
                "permission_denied"
            }
            "detached" | "wrong_profile" => "permission_denied",
            "stale" => "stale_epoch",
            "revoked" => {
                h.unowned = true;
                "permission_denied"
            }
            "revision" => {
                p["expected_revision"] = json!(2);
                "revision_conflict"
            }
            "generation" => {
                p["expected_generation"] = json!(1);
                "stale_generation"
            }
            "zero" => {
                p["payload"]["keep_last"] = json!(0);
                "invalid_params"
            }
            "oversized" => {
                p["payload"]["keep_last"] = json!(101);
                "invalid_params"
            }
            "stray" => {
                p["payload"]["messages"] = json!([]);
                "invalid_params"
            }
            "aggressive" => {
                p["payload"] = json!({"focus":"--aggressive"});
                "unsupported_compress_options"
            }
            "checkpoint" => {
                let mut v = reset::saved(&db);
                v["policy"]["config_json"] =
                    json!(json!({"compression":{"checkpoint_required":true}}).to_string());
                reset::save(&db, &v);
                "compression_checkpoint_required"
            }
            "codex" => {
                h.mode = "codex_app_server";
                "runtime_coordination_required"
            }
            "invalid_mode" => {
                p["payload"]["partial"] = json!(false);
                "invalid_params"
            }
            "invalid_focus" => {
                p["payload"]["focus"] = json!({});
                "invalid_params"
            }
            "invalid_preview" => {
                p["payload"]["preview"] = json!(1);
                "invalid_params"
            }
            _ => {
                p["payload"]["partial"] = json!("true");
                "invalid_params"
            }
        };
        let mut w = WithCompression {
            runtime: &repo,
            host: &mut h,
            profile: if kind == "wrong_profile" {
                "else"
            } else {
                "work"
            },
            epoch: if kind == "stale" { 2 } else { 4 },
        };
        let reply = rpc(&mut transport, &mut w, "session.mutate", p.clone());
        if !expected.is_empty() {
            assert_eq!(reply["error"]["message"], expected, "{reply}");
            assert!(h.events.is_empty() && h.head.borrow().is_empty())
        } else if kind == "apply" {
            assert_eq!(reply["result"]["message_count"], 4, "{reply}");
            assert_eq!(reply["result"]["target_session_id"], target);
            assert_eq!(rpc(&mut transport, &mut w, "session.mutate", p), reply);
            assert_eq!(h.events.last(), Some(&"restore"));
            assert_eq!(h.events.contains(&"hook"), !safe)
        } else {
            assert_eq!(reply["result"]["status"], kind, "{reply}")
        }
        assert_eq!(
            repo.has_mutation_receipt("owner", &root(), "copy").unwrap(),
            kind == "apply"
        );
        if kind != "apply" {
            assert_eq!(before, rows(&db, &target))
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_safe_apply, 0, true, "apply");
    case!(root_safe_preview, 0, true, "preview");
    case!(root_safe_noop, 0, true, "noop");
    case!(root_safe_missing, 0, true, "missing");
    case!(root_safe_denied, 0, true, "denied");
    case!(root_safe_detached, 0, true, "detached");
    case!(root_safe_wrong_profile, 0, true, "wrong_profile");
    case!(root_safe_stale, 0, true, "stale");
    case!(root_safe_revoked, 0, true, "revoked");
    case!(root_safe_revision, 0, true, "revision");
    case!(root_safe_generation, 0, true, "generation");
    case!(root_safe_zero, 0, true, "zero");
    case!(root_safe_oversized, 0, true, "oversized");
    case!(root_safe_stray, 0, true, "stray");
    case!(root_safe_aggressive, 0, true, "aggressive");
    case!(root_safe_checkpoint, 0, true, "checkpoint");
    case!(root_safe_codex, 0, true, "codex");
    case!(root_safe_invalid_mode, 0, true, "invalid_mode");
    case!(root_safe_invalid_focus, 0, true, "invalid_focus");
    case!(root_safe_invalid_preview, 0, true, "invalid_preview");
    case!(root_safe_invalid_partial, 0, true, "invalid_partial");
    case!(root_regular_apply, 0, false, "apply");
    case!(root_regular_preview, 0, false, "preview");
    case!(root_regular_noop, 0, false, "noop");
    case!(root_regular_missing, 0, false, "missing");
    case!(root_regular_denied, 0, false, "denied");
    case!(root_regular_detached, 0, false, "detached");
    case!(root_regular_wrong_profile, 0, false, "wrong_profile");
    case!(root_regular_stale, 0, false, "stale");
    case!(root_regular_revoked, 0, false, "revoked");
    case!(root_regular_revision, 0, false, "revision");
    case!(root_regular_generation, 0, false, "generation");
    case!(root_regular_zero, 0, false, "zero");
    case!(root_regular_oversized, 0, false, "oversized");
    case!(root_regular_stray, 0, false, "stray");
    case!(root_regular_aggressive, 0, false, "aggressive");
    case!(root_regular_checkpoint, 0, false, "checkpoint");
    case!(root_regular_codex, 0, false, "codex");
    case!(root_regular_invalid_mode, 0, false, "invalid_mode");
    case!(root_regular_invalid_focus, 0, false, "invalid_focus");
    case!(root_regular_invalid_preview, 0, false, "invalid_preview");
    case!(root_regular_invalid_partial, 0, false, "invalid_partial");
    case!(child_safe_apply, 1, true, "apply");
    case!(child_safe_preview, 1, true, "preview");
    case!(child_safe_noop, 1, true, "noop");
    case!(child_safe_missing, 1, true, "missing");
    case!(child_safe_denied, 1, true, "denied");
    case!(child_safe_detached, 1, true, "detached");
    case!(child_safe_wrong_profile, 1, true, "wrong_profile");
    case!(child_safe_stale, 1, true, "stale");
    case!(child_safe_revoked, 1, true, "revoked");
    case!(child_safe_revision, 1, true, "revision");
    case!(child_safe_generation, 1, true, "generation");
    case!(child_safe_zero, 1, true, "zero");
    case!(child_safe_oversized, 1, true, "oversized");
    case!(child_safe_stray, 1, true, "stray");
    case!(child_safe_aggressive, 1, true, "aggressive");
    case!(child_safe_checkpoint, 1, true, "checkpoint");
    case!(child_safe_codex, 1, true, "codex");
    case!(child_safe_invalid_mode, 1, true, "invalid_mode");
    case!(child_safe_invalid_focus, 1, true, "invalid_focus");
    case!(child_safe_invalid_preview, 1, true, "invalid_preview");
    case!(child_safe_invalid_partial, 1, true, "invalid_partial");
    case!(child_regular_apply, 1, false, "apply");
    case!(child_regular_preview, 1, false, "preview");
    case!(child_regular_noop, 1, false, "noop");
    case!(child_regular_missing, 1, false, "missing");
    case!(child_regular_denied, 1, false, "denied");
    case!(child_regular_detached, 1, false, "detached");
    case!(child_regular_wrong_profile, 1, false, "wrong_profile");
    case!(child_regular_stale, 1, false, "stale");
    case!(child_regular_revoked, 1, false, "revoked");
    case!(child_regular_revision, 1, false, "revision");
    case!(child_regular_generation, 1, false, "generation");
    case!(child_regular_zero, 1, false, "zero");
    case!(child_regular_oversized, 1, false, "oversized");
    case!(child_regular_stray, 1, false, "stray");
    case!(child_regular_aggressive, 1, false, "aggressive");
    case!(child_regular_checkpoint, 1, false, "checkpoint");
    case!(child_regular_codex, 1, false, "codex");
    case!(child_regular_invalid_mode, 1, false, "invalid_mode");
    case!(child_regular_invalid_focus, 1, false, "invalid_focus");
    case!(child_regular_invalid_preview, 1, false, "invalid_preview");
    case!(child_regular_invalid_partial, 1, false, "invalid_partial");
    case!(grandchild_safe_apply, 2, true, "apply");
    case!(grandchild_safe_preview, 2, true, "preview");
    case!(grandchild_safe_noop, 2, true, "noop");
    case!(grandchild_safe_missing, 2, true, "missing");
    case!(grandchild_safe_denied, 2, true, "denied");
    case!(grandchild_safe_detached, 2, true, "detached");
    case!(grandchild_safe_wrong_profile, 2, true, "wrong_profile");
    case!(grandchild_safe_stale, 2, true, "stale");
    case!(grandchild_safe_revoked, 2, true, "revoked");
    case!(grandchild_safe_revision, 2, true, "revision");
    case!(grandchild_safe_generation, 2, true, "generation");
    case!(grandchild_safe_zero, 2, true, "zero");
    case!(grandchild_safe_oversized, 2, true, "oversized");
    case!(grandchild_safe_stray, 2, true, "stray");
    case!(grandchild_safe_aggressive, 2, true, "aggressive");
    case!(grandchild_safe_checkpoint, 2, true, "checkpoint");
    case!(grandchild_safe_codex, 2, true, "codex");
    case!(grandchild_safe_invalid_mode, 2, true, "invalid_mode");
    case!(grandchild_safe_invalid_focus, 2, true, "invalid_focus");
    case!(grandchild_safe_invalid_preview, 2, true, "invalid_preview");
    case!(grandchild_safe_invalid_partial, 2, true, "invalid_partial");
    case!(grandchild_regular_apply, 2, false, "apply");
    case!(grandchild_regular_preview, 2, false, "preview");
    case!(grandchild_regular_noop, 2, false, "noop");
    case!(grandchild_regular_missing, 2, false, "missing");
    case!(grandchild_regular_denied, 2, false, "denied");
    case!(grandchild_regular_detached, 2, false, "detached");
    case!(grandchild_regular_wrong_profile, 2, false, "wrong_profile");
    case!(grandchild_regular_stale, 2, false, "stale");
    case!(grandchild_regular_revoked, 2, false, "revoked");
    case!(grandchild_regular_revision, 2, false, "revision");
    case!(grandchild_regular_generation, 2, false, "generation");
    case!(grandchild_regular_zero, 2, false, "zero");
    case!(grandchild_regular_oversized, 2, false, "oversized");
    case!(grandchild_regular_stray, 2, false, "stray");
    case!(grandchild_regular_aggressive, 2, false, "aggressive");
    case!(grandchild_regular_checkpoint, 2, false, "checkpoint");
    case!(grandchild_regular_codex, 2, false, "codex");
    case!(grandchild_regular_invalid_mode, 2, false, "invalid_mode");
    case!(grandchild_regular_invalid_focus, 2, false, "invalid_focus");
    case!(
        grandchild_regular_invalid_preview,
        2,
        false,
        "invalid_preview"
    );
    case!(
        grandchild_regular_invalid_partial,
        2,
        false,
        "invalid_partial"
    );
}
mod boundaries {
    use super::*;
    fn check(depth: usize, action: &'static str, shape: &str) {
        let (db, repo, target) = setup(depth, false, 4);
        let mut h = Engine {
            action,
            ..Default::default()
        };
        let mut user = rows(&db, &target)[4].clone();
        match shape {
            "image" => user["content"] = json!([{"type":"image","url":"local"}]),
            "labels" => user["display_metadata"] = json!({"data_use":["private"]}),
            "hidden" => user["_data_use"] = json!(["isolated"]),
            "tool" => {
                db.execute("UPDATE messages SET body=json_set(body,'$.role','tool','$.tool_call_id','call') WHERE session_id=? AND seq=5",[&target]).unwrap();
            }
            _ => {}
        }
        db.execute(
            "UPDATE messages SET body=? WHERE session_id=? AND seq=4",
            params![user.to_string(), target],
        )
        .unwrap();
        let answer = run(&repo, &mut h, &request(json!({"focus":"here 2"}))).unwrap();
        assert_eq!(h.head.borrow().len(), 4);
        assert_eq!(h.target.borrow().as_str(), target);
        let all = rows(&db, &target);
        assert!(all[..8]
            .iter()
            .all(|v| v["active"] == 0 && v["compacted"] == 1));
        let active = live(&db, &target);
        let merge = matches!(action, "normal" | "tagged") && !matches!(shape, "image" | "hidden");
        let expected = match action {
            "assistant" => 5,
            "carried" => 6,
            _ if merge => 4,
            _ => 6,
        };
        assert_eq!(active.len(), expected);
        assert_eq!(answer["message_count"], expected);
        assert_eq!(active[0]["_compressed_summary"], true);
        if merge {
            assert_eq!(active[0]["content"], "要約\n\nuser 2");
            if shape == "labels" {
                assert_eq!(
                    active[0]["data_use"],
                    if action == "tagged" {
                        json!(["local", "private"])
                    } else {
                        json!(["private"])
                    }
                );
                assert_eq!(
                    active[0]["display_metadata"]["data_use"],
                    active[0]["data_use"]
                )
            }
        } else {
            let index = expected - 4;
            assert_eq!(active[index]["content"], user["content"]);
            assert_eq!(active[index]["timestamp"], 5);
            if action == "normal" || action == "tagged" {
                assert_eq!(active[1]["role"], "assistant");
                assert_eq!(active[1]["content"], "")
            }
        }
        if shape == "tool" {
            assert_eq!(active[expected - 3]["tool_call_id"], "call")
        }
        assert_eq!(active.last().unwrap()["message_uid"], "assistant-3");
        assert!(active.iter().all(|m| m.get("_row_id").is_none()
            && m.get("session_id").is_none()
            && m["compacted"] == 0));
        assert_eq!(answer["summary"]["messages_removed"], 8 - expected);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_normal_text, 0, "normal", "text");
    case!(root_normal_image, 0, "normal", "image");
    case!(root_normal_labels, 0, "normal", "labels");
    case!(root_normal_hidden, 0, "normal", "hidden");
    case!(root_normal_tool, 0, "normal", "tool");
    case!(root_tagged_text, 0, "tagged", "text");
    case!(root_tagged_image, 0, "tagged", "image");
    case!(root_tagged_labels, 0, "tagged", "labels");
    case!(root_tagged_hidden, 0, "tagged", "hidden");
    case!(root_tagged_tool, 0, "tagged", "tool");
    case!(root_assistant_text, 0, "assistant", "text");
    case!(root_assistant_image, 0, "assistant", "image");
    case!(root_assistant_labels, 0, "assistant", "labels");
    case!(root_assistant_hidden, 0, "assistant", "hidden");
    case!(root_assistant_tool, 0, "assistant", "tool");
    case!(root_carried_text, 0, "carried", "text");
    case!(root_carried_image, 0, "carried", "image");
    case!(root_carried_labels, 0, "carried", "labels");
    case!(root_carried_hidden, 0, "carried", "hidden");
    case!(root_carried_tool, 0, "carried", "tool");
    case!(child_normal_text, 1, "normal", "text");
    case!(child_normal_image, 1, "normal", "image");
    case!(child_normal_labels, 1, "normal", "labels");
    case!(child_normal_hidden, 1, "normal", "hidden");
    case!(child_normal_tool, 1, "normal", "tool");
    case!(child_tagged_text, 1, "tagged", "text");
    case!(child_tagged_image, 1, "tagged", "image");
    case!(child_tagged_labels, 1, "tagged", "labels");
    case!(child_tagged_hidden, 1, "tagged", "hidden");
    case!(child_tagged_tool, 1, "tagged", "tool");
    case!(child_assistant_text, 1, "assistant", "text");
    case!(child_assistant_image, 1, "assistant", "image");
    case!(child_assistant_labels, 1, "assistant", "labels");
    case!(child_assistant_hidden, 1, "assistant", "hidden");
    case!(child_assistant_tool, 1, "assistant", "tool");
    case!(child_carried_text, 1, "carried", "text");
    case!(child_carried_image, 1, "carried", "image");
    case!(child_carried_labels, 1, "carried", "labels");
    case!(child_carried_hidden, 1, "carried", "hidden");
    case!(child_carried_tool, 1, "carried", "tool");
    case!(grandchild_normal_text, 2, "normal", "text");
    case!(grandchild_normal_image, 2, "normal", "image");
    case!(grandchild_normal_labels, 2, "normal", "labels");
    case!(grandchild_normal_hidden, 2, "normal", "hidden");
    case!(grandchild_normal_tool, 2, "normal", "tool");
    case!(grandchild_tagged_text, 2, "tagged", "text");
    case!(grandchild_tagged_image, 2, "tagged", "image");
    case!(grandchild_tagged_labels, 2, "tagged", "labels");
    case!(grandchild_tagged_hidden, 2, "tagged", "hidden");
    case!(grandchild_tagged_tool, 2, "tagged", "tool");
    case!(grandchild_assistant_text, 2, "assistant", "text");
    case!(grandchild_assistant_image, 2, "assistant", "image");
    case!(grandchild_assistant_labels, 2, "assistant", "labels");
    case!(grandchild_assistant_hidden, 2, "assistant", "hidden");
    case!(grandchild_assistant_tool, 2, "assistant", "tool");
    case!(grandchild_carried_text, 2, "carried", "text");
    case!(grandchild_carried_image, 2, "carried", "image");
    case!(grandchild_carried_labels, 2, "carried", "labels");
    case!(grandchild_carried_hidden, 2, "carried", "hidden");
    case!(grandchild_carried_tool, 2, "carried", "tool");
}
mod authority {
    use super::*;
    fn check(depth: usize, guard: &str, mode: &str) {
        let (db, repo, target) = setup(depth, false, 4);
        let mut h = Engine::default();
        let p = request(json!({"preview":mode=="preview"}));
        let mut control = actor(match guard {
            "no_read" => &["control"],
            "no_control" => &["read"],
            _ => &["read", "control"],
        });
        let mut profile = "work";
        let mut epoch = 4;
        let expected = match guard {
            "owner" => {
                control = AuthorityConnection::new(
                    "work",
                    "inst",
                    &json!({"user_id":"someone","capabilities":["session:read","session:control"]}),
                    false,
                )
                .unwrap();
                control.attach(&root(), 0, |_, _, _| true).unwrap();
                "permission_denied"
            }
            "profile" => {
                profile = "foreign";
                "permission_denied"
            }
            "epoch" => {
                epoch = 8;
                "stale_epoch"
            }
            "permission" => {
                h.denied = Some(1);
                "permission_denied"
            }
            "closed" => {
                control.close();
                "runtime_retired"
            }
            "detached" => {
                control.detach(&root());
                "permission_denied"
            }
            "bad_snapshot" => {
                let mut v = reset::saved(&db);
                v["entry"]["session_id"] = json!("another");
                reset::save(&db, &v);
                "storage_unavailable"
            }
            "missing_binding" => {
                db.execute(
                    "DELETE FROM state_meta WHERE key=?",
                    [format!("{POLICY_PREFIX}{}", root())],
                )
                .unwrap();
                "runtime_coordination_required"
            }
            "busy" => {
                admit(&db, &target, "started", Some(1));
                "session_busy"
            }
            _ => "permission_denied",
        };
        let before = rows(&db, &target);
        let err = compress_session(&repo, epoch, profile, &control, &p, &mut h).unwrap_err();
        assert_eq!(err.reason, expected);
        assert!(
            h.target.borrow().is_empty() && h.estimates.borrow().is_empty() && h.events.is_empty()
        );
        assert_eq!(before, rows(&db, &target));
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_owner_preview, 0, "owner", "preview");
    case!(root_owner_apply, 0, "owner", "apply");
    case!(root_profile_preview, 0, "profile", "preview");
    case!(root_profile_apply, 0, "profile", "apply");
    case!(root_epoch_preview, 0, "epoch", "preview");
    case!(root_epoch_apply, 0, "epoch", "apply");
    case!(root_permission_preview, 0, "permission", "preview");
    case!(root_permission_apply, 0, "permission", "apply");
    case!(root_closed_preview, 0, "closed", "preview");
    case!(root_closed_apply, 0, "closed", "apply");
    case!(root_detached_preview, 0, "detached", "preview");
    case!(root_detached_apply, 0, "detached", "apply");
    case!(root_no_read_preview, 0, "no_read", "preview");
    case!(root_no_read_apply, 0, "no_read", "apply");
    case!(root_no_control_preview, 0, "no_control", "preview");
    case!(root_no_control_apply, 0, "no_control", "apply");
    case!(root_bad_snapshot_preview, 0, "bad_snapshot", "preview");
    case!(root_bad_snapshot_apply, 0, "bad_snapshot", "apply");
    case!(
        root_missing_binding_preview,
        0,
        "missing_binding",
        "preview"
    );
    case!(root_missing_binding_apply, 0, "missing_binding", "apply");
    case!(root_busy_preview, 0, "busy", "preview");
    case!(root_busy_apply, 0, "busy", "apply");
    case!(child_owner_preview, 1, "owner", "preview");
    case!(child_owner_apply, 1, "owner", "apply");
    case!(child_profile_preview, 1, "profile", "preview");
    case!(child_profile_apply, 1, "profile", "apply");
    case!(child_epoch_preview, 1, "epoch", "preview");
    case!(child_epoch_apply, 1, "epoch", "apply");
    case!(child_permission_preview, 1, "permission", "preview");
    case!(child_permission_apply, 1, "permission", "apply");
    case!(child_closed_preview, 1, "closed", "preview");
    case!(child_closed_apply, 1, "closed", "apply");
    case!(child_detached_preview, 1, "detached", "preview");
    case!(child_detached_apply, 1, "detached", "apply");
    case!(child_no_read_preview, 1, "no_read", "preview");
    case!(child_no_read_apply, 1, "no_read", "apply");
    case!(child_no_control_preview, 1, "no_control", "preview");
    case!(child_no_control_apply, 1, "no_control", "apply");
    case!(child_bad_snapshot_preview, 1, "bad_snapshot", "preview");
    case!(child_bad_snapshot_apply, 1, "bad_snapshot", "apply");
    case!(
        child_missing_binding_preview,
        1,
        "missing_binding",
        "preview"
    );
    case!(child_missing_binding_apply, 1, "missing_binding", "apply");
    case!(child_busy_preview, 1, "busy", "preview");
    case!(child_busy_apply, 1, "busy", "apply");
    case!(grandchild_owner_preview, 2, "owner", "preview");
    case!(grandchild_owner_apply, 2, "owner", "apply");
    case!(grandchild_profile_preview, 2, "profile", "preview");
    case!(grandchild_profile_apply, 2, "profile", "apply");
    case!(grandchild_epoch_preview, 2, "epoch", "preview");
    case!(grandchild_epoch_apply, 2, "epoch", "apply");
    case!(grandchild_permission_preview, 2, "permission", "preview");
    case!(grandchild_permission_apply, 2, "permission", "apply");
    case!(grandchild_closed_preview, 2, "closed", "preview");
    case!(grandchild_closed_apply, 2, "closed", "apply");
    case!(grandchild_detached_preview, 2, "detached", "preview");
    case!(grandchild_detached_apply, 2, "detached", "apply");
    case!(grandchild_no_read_preview, 2, "no_read", "preview");
    case!(grandchild_no_read_apply, 2, "no_read", "apply");
    case!(grandchild_no_control_preview, 2, "no_control", "preview");
    case!(grandchild_no_control_apply, 2, "no_control", "apply");
    case!(
        grandchild_bad_snapshot_preview,
        2,
        "bad_snapshot",
        "preview"
    );
    case!(grandchild_bad_snapshot_apply, 2, "bad_snapshot", "apply");
    case!(
        grandchild_missing_binding_preview,
        2,
        "missing_binding",
        "preview"
    );
    case!(
        grandchild_missing_binding_apply,
        2,
        "missing_binding",
        "apply"
    );
    case!(grandchild_busy_preview, 2, "busy", "preview");
    case!(grandchild_busy_apply, 2, "busy", "apply");
}
mod subscription {
    use super::*;
    fn check(depth: usize, op: &str) {
        let (db, repo, target) = setup(depth, false, 3);
        let mut h = Engine::default();
        let before = rows(&db, &target);
        let mut wrapper = WithCompression {
            host: &mut h,
            runtime: &repo,
            profile: "work",
            epoch: 4,
        };
        let mut p = request(json!({}));
        p["operation"] = json!(op);
        let a = actor(&["read", "control", "create"]);
        assert_eq!(
            wrapper.call(&a, "session.mutate", &p).unwrap_err().reason,
            "fallback"
        );
        assert_eq!(
            wrapper
                .call(&a, "session.resume", &request(json!({})))
                .unwrap_err()
                .reason,
            "fallback"
        );
        assert!(wrapper.host.events.is_empty());
        assert_eq!(wrapper.host.checks.get(), 0);
        assert_eq!(before, rows(&db, &target));
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_rename, 0, "rename");
    case!(root_sidebar, 0, "sidebar");
    case!(root_rewind, 0, "rewind");
    case!(root_archive, 0, "archive");
    case!(root_delete, 0, "delete");
    case!(root_reset, 0, "reset");
    case!(root_branch, 0, "branch");
    case!(root_model, 0, "model");
    case!(child_rename, 1, "rename");
    case!(child_sidebar, 1, "sidebar");
    case!(child_rewind, 1, "rewind");
    case!(child_archive, 1, "archive");
    case!(child_delete, 1, "delete");
    case!(child_reset, 1, "reset");
    case!(child_branch, 1, "branch");
    case!(child_model, 1, "model");
    case!(grandchild_rename, 2, "rename");
    case!(grandchild_sidebar, 2, "sidebar");
    case!(grandchild_rewind, 2, "rewind");
    case!(grandchild_archive, 2, "archive");
    case!(grandchild_delete, 2, "delete");
    case!(grandchild_reset, 2, "reset");
    case!(grandchild_branch, 2, "branch");
    case!(grandchild_model, 2, "model");
}
