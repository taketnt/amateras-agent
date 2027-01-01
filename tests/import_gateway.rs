#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;
use client::*;
#[path = "transfer/imports.rs"]
pub mod imports;
use imports::*;
mod wire {
    use super::*;
    fn check(shape: &str, action: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        let mut t = link();
        let (sid, data) = match shape {
            "mixed" => ("a", json!([{"id":"a"},{"id":"b","parent_session_id":"a"}])),
            "numeric" => ("123", json!([{"id":123}])),
            "unicode" => ("履歴", json!([{"id":" 履歴 "}])),
            _ => ("a", json!([{"id":"a"}])),
        };
        let mut p = request(sid, data);
        let expected = match action {
            "denied" => {
                h.deny = Some(1);
                "permission_denied"
            }
            "revoked" => {
                h.deny = Some(2);
                "permission_denied"
            }
            "mismatch" => "profile_mismatch",
            "stale" => "stale_epoch",
            "future" => {
                p["expected_revision"] = json!(1);
                "revision_conflict"
            }
            "generation" => {
                p["expected_generation"] = json!(0);
                "stale_generation"
            }
            "extra" => {
                p["owner"] = json!("me");
                "invalid_params"
            }
            "wrong_id" => {
                p["session_id"] = json!("other");
                "invalid_params"
            }
            "missing_rows" => {
                p["payload"] = json!({});
                "invalid_params"
            }
            "duplicate" => {
                p["payload"]["sessions"] = json!([{"id":sid},{"id":sid}]);
                "invalid_params"
            }
            "empty" => {
                p["payload"]["sessions"] = json!([]);
                "invalid_params"
            }
            "unrelated" => {
                p["operation"] = json!("reset");
                "permission_denied"
            }
            _ => "",
        };
        let mut wrapper = WithImports {
            runtime: &repo,
            host: &mut h,
            profile: if action == "mismatch" {
                "other"
            } else {
                "work"
            },
            epoch: if action == "stale" { 3 } else { 4 },
        };
        let reply = rpc(&mut t, &mut wrapper, "session.mutate", p.clone());
        if !expected.is_empty() {
            assert_eq!(reply["error"]["message"], expected, "{reply}");
            empty(&db);
            assert!(h.events.is_empty());
            return;
        }
        assert_eq!(reply["result"]["session_id"], sid, "{reply}");
        let n = if shape == "mixed" { 2 } else { 1 };
        assert_eq!(reply["result"]["imported"], n);
        assert_eq!(count(&db, "sessions"), n);
        if action != "success" {
            match action {
                "changed" => p["payload"]["sessions"][0]["title"] = json!("changed"),
                "changed_revision" => p["expected_revision"] = json!(1),
                "changed_generation" => p["expected_generation"] = json!(0),
                _ => {}
            }
            let again = rpc(&mut t, &mut wrapper, "session.mutate", p);
            if action == "retry" {
                assert_eq!(again, reply)
            } else {
                assert_eq!(again["error"]["message"], "admission_conflict", "{again}")
            }
        }
        assert_eq!(h.events.len(), 1);
        assert_eq!(h.checks.borrow()[0][0], sid);
        assert_eq!(get(&db, sid, "runtime_revision").unwrap(), "1");
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(single_success, "single", "success");
    case!(single_retry, "single", "retry");
    case!(single_changed, "single", "changed");
    case!(single_changed_revision, "single", "changed_revision");
    case!(single_changed_generation, "single", "changed_generation");
    case!(single_denied, "single", "denied");
    case!(single_revoked, "single", "revoked");
    case!(single_mismatch, "single", "mismatch");
    case!(single_stale, "single", "stale");
    case!(single_future, "single", "future");
    case!(single_generation, "single", "generation");
    case!(single_extra, "single", "extra");
    case!(single_wrong_id, "single", "wrong_id");
    case!(single_missing_rows, "single", "missing_rows");
    case!(single_duplicate, "single", "duplicate");
    case!(single_empty, "single", "empty");
    case!(single_unrelated, "single", "unrelated");
    case!(mixed_success, "mixed", "success");
    case!(mixed_retry, "mixed", "retry");
    case!(mixed_changed, "mixed", "changed");
    case!(mixed_changed_revision, "mixed", "changed_revision");
    case!(mixed_changed_generation, "mixed", "changed_generation");
    case!(mixed_denied, "mixed", "denied");
    case!(mixed_revoked, "mixed", "revoked");
    case!(mixed_mismatch, "mixed", "mismatch");
    case!(mixed_stale, "mixed", "stale");
    case!(mixed_future, "mixed", "future");
    case!(mixed_generation, "mixed", "generation");
    case!(mixed_extra, "mixed", "extra");
    case!(mixed_wrong_id, "mixed", "wrong_id");
    case!(mixed_missing_rows, "mixed", "missing_rows");
    case!(mixed_duplicate, "mixed", "duplicate");
    case!(mixed_empty, "mixed", "empty");
    case!(mixed_unrelated, "mixed", "unrelated");
    case!(numeric_success, "numeric", "success");
    case!(numeric_retry, "numeric", "retry");
    case!(numeric_changed, "numeric", "changed");
    case!(numeric_changed_revision, "numeric", "changed_revision");
    case!(numeric_changed_generation, "numeric", "changed_generation");
    case!(numeric_denied, "numeric", "denied");
    case!(numeric_revoked, "numeric", "revoked");
    case!(numeric_mismatch, "numeric", "mismatch");
    case!(numeric_stale, "numeric", "stale");
    case!(numeric_future, "numeric", "future");
    case!(numeric_generation, "numeric", "generation");
    case!(numeric_extra, "numeric", "extra");
    case!(numeric_wrong_id, "numeric", "wrong_id");
    case!(numeric_missing_rows, "numeric", "missing_rows");
    case!(numeric_duplicate, "numeric", "duplicate");
    case!(numeric_empty, "numeric", "empty");
    case!(numeric_unrelated, "numeric", "unrelated");
    case!(unicode_success, "unicode", "success");
    case!(unicode_retry, "unicode", "retry");
    case!(unicode_changed, "unicode", "changed");
    case!(unicode_changed_revision, "unicode", "changed_revision");
    case!(unicode_changed_generation, "unicode", "changed_generation");
    case!(unicode_denied, "unicode", "denied");
    case!(unicode_revoked, "unicode", "revoked");
    case!(unicode_mismatch, "unicode", "mismatch");
    case!(unicode_stale, "unicode", "stale");
    case!(unicode_future, "unicode", "future");
    case!(unicode_generation, "unicode", "generation");
    case!(unicode_extra, "unicode", "extra");
    case!(unicode_wrong_id, "unicode", "wrong_id");
    case!(unicode_missing_rows, "unicode", "missing_rows");
    case!(unicode_duplicate, "unicode", "duplicate");
    case!(unicode_empty, "unicode", "empty");
    case!(unicode_unrelated, "unicode", "unrelated");
}
mod authority {
    use super::*;
    fn check(caps: &str, shape: &str, step: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        let p = request(
            "one",
            if shape == "one" {
                json!([{"id":"one"}])
            } else {
                json!([{"id":"one"},{"id":"two"}])
            },
        );
        if step == "replay" {
            send(&repo, &mut h, &p).unwrap();
            h = Receiver::default()
        }
        let mut a = actor(match caps {
            "reader" => &["read"],
            "creator" => &["create"],
            "controller" => &["control"],
            "read_control" => &["read", "control"],
            "create_control" => &["create", "control"],
            _ => &["read", "create"],
        });
        if caps == "closed" {
            a.close()
        }
        let result = import_sessions(&repo, 4, "work", &a, &p, &mut h);
        if caps == "granted" {
            assert!(result.is_ok());
            assert_eq!(h.events.len(), usize::from(step == "new"))
        } else {
            assert_eq!(
                result.unwrap_err().reason,
                if caps == "closed" {
                    "runtime_retired"
                } else {
                    "permission_denied"
                }
            );
            assert!(h.checks.borrow().is_empty());
            if step == "new" {
                empty(&db)
            }
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(reader_one_new, "reader", "one", "new");
    case!(reader_one_replay, "reader", "one", "replay");
    case!(reader_many_new, "reader", "many", "new");
    case!(reader_many_replay, "reader", "many", "replay");
    case!(creator_one_new, "creator", "one", "new");
    case!(creator_one_replay, "creator", "one", "replay");
    case!(creator_many_new, "creator", "many", "new");
    case!(creator_many_replay, "creator", "many", "replay");
    case!(controller_one_new, "controller", "one", "new");
    case!(controller_one_replay, "controller", "one", "replay");
    case!(controller_many_new, "controller", "many", "new");
    case!(controller_many_replay, "controller", "many", "replay");
    case!(read_control_one_new, "read_control", "one", "new");
    case!(read_control_one_replay, "read_control", "one", "replay");
    case!(read_control_many_new, "read_control", "many", "new");
    case!(read_control_many_replay, "read_control", "many", "replay");
    case!(create_control_one_new, "create_control", "one", "new");
    case!(create_control_one_replay, "create_control", "one", "replay");
    case!(create_control_many_new, "create_control", "many", "new");
    case!(
        create_control_many_replay,
        "create_control",
        "many",
        "replay"
    );
    case!(closed_one_new, "closed", "one", "new");
    case!(closed_one_replay, "closed", "one", "replay");
    case!(closed_many_new, "closed", "many", "new");
    case!(closed_many_replay, "closed", "many", "replay");
    case!(granted_one_new, "granted", "one", "new");
    case!(granted_one_replay, "granted", "one", "replay");
    case!(granted_many_new, "granted", "many", "new");
    case!(granted_many_replay, "granted", "many", "replay");
}
mod claims {
    use super::*;
    fn check(kind: &str, stage: &str, form: &str) {
        let (db, repo) = open();
        let mut h = Receiver::default();
        let p = request(
            "a",
            json!([{"id":if form=="raw"{"a"}else{" a "}},{"id":"b"}]),
        );
        if stage == "replay" {
            send(&repo, &mut h, &p).unwrap();
        }
        let mut claim = ImportControl {
            actor: HistoryActor {
                subject: "owner".into(),
                profile_id: "work".into(),
                login_label: None,
                may_create: true,
            },
            session_ids: vec!["a".into(), "b".into()],
        };
        match kind {
            "wrong_subject" => claim.actor.subject = "other".into(),
            "blank_profile" => claim.actor.profile_id = " ".into(),
            "cannot_create" => claim.actor.may_create = false,
            "extra" => claim.session_ids.push("c".into()),
            "missing" => claim.session_ids.truncate(1),
            "reverse" => claim.session_ids.reverse(),
            "duplicate" => claim.session_ids[1] = "a".into(),
            _ => {}
        }
        let history = (kind != "absent").then_some(HistoryWrite::ImportControl(claim));
        let cmd = parse_mutation("import", &p["payload"]).unwrap();
        let result = repo.mutate(
            4,
            "owner",
            if kind == "wrong_anchor" { "b" } else { "a" },
            "bring",
            0,
            &cmd,
            None,
            None,
            history.as_ref(),
            None,
            None,
            None,
        );
        let why = match kind {
            "absent" => "runtime_coordination_required",
            "wrong_subject" | "blank_profile" | "cannot_create" => "permission_denied",
            _ => "invalid_params",
        };
        assert_eq!(result.unwrap_err().refusal_reason(), Some(why));
        if stage == "clean" {
            empty(&db)
        } else {
            assert_eq!(count(&db, "sessions"), 2)
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(absent_clean_raw, "absent", "clean", "raw");
    case!(absent_clean_padded, "absent", "clean", "padded");
    case!(absent_replay_raw, "absent", "replay", "raw");
    case!(absent_replay_padded, "absent", "replay", "padded");
    case!(wrong_subject_clean_raw, "wrong_subject", "clean", "raw");
    case!(
        wrong_subject_clean_padded,
        "wrong_subject",
        "clean",
        "padded"
    );
    case!(wrong_subject_replay_raw, "wrong_subject", "replay", "raw");
    case!(
        wrong_subject_replay_padded,
        "wrong_subject",
        "replay",
        "padded"
    );
    case!(blank_profile_clean_raw, "blank_profile", "clean", "raw");
    case!(
        blank_profile_clean_padded,
        "blank_profile",
        "clean",
        "padded"
    );
    case!(blank_profile_replay_raw, "blank_profile", "replay", "raw");
    case!(
        blank_profile_replay_padded,
        "blank_profile",
        "replay",
        "padded"
    );
    case!(cannot_create_clean_raw, "cannot_create", "clean", "raw");
    case!(
        cannot_create_clean_padded,
        "cannot_create",
        "clean",
        "padded"
    );
    case!(cannot_create_replay_raw, "cannot_create", "replay", "raw");
    case!(
        cannot_create_replay_padded,
        "cannot_create",
        "replay",
        "padded"
    );
    case!(extra_clean_raw, "extra", "clean", "raw");
    case!(extra_clean_padded, "extra", "clean", "padded");
    case!(extra_replay_raw, "extra", "replay", "raw");
    case!(extra_replay_padded, "extra", "replay", "padded");
    case!(missing_clean_raw, "missing", "clean", "raw");
    case!(missing_clean_padded, "missing", "clean", "padded");
    case!(missing_replay_raw, "missing", "replay", "raw");
    case!(missing_replay_padded, "missing", "replay", "padded");
    case!(reverse_clean_raw, "reverse", "clean", "raw");
    case!(reverse_clean_padded, "reverse", "clean", "padded");
    case!(reverse_replay_raw, "reverse", "replay", "raw");
    case!(reverse_replay_padded, "reverse", "replay", "padded");
    case!(duplicate_clean_raw, "duplicate", "clean", "raw");
    case!(duplicate_clean_padded, "duplicate", "clean", "padded");
    case!(duplicate_replay_raw, "duplicate", "replay", "raw");
    case!(duplicate_replay_padded, "duplicate", "replay", "padded");
    case!(wrong_anchor_clean_raw, "wrong_anchor", "clean", "raw");
    case!(wrong_anchor_clean_padded, "wrong_anchor", "clean", "padded");
    case!(wrong_anchor_replay_raw, "wrong_anchor", "replay", "raw");
    case!(
        wrong_anchor_replay_padded,
        "wrong_anchor",
        "replay",
        "padded"
    );
}
