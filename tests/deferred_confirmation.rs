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
use pending::*;

mod guarded {
    use super::*;
    fn check(depth: usize, kind: &str, companion: &str, scenario: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner {
            persistent: true,
            warnings: vec![json!({"kind":"cost","message":"Check cost"})],
            ..Default::default()
        };
        admit(&db, &target, "started", Some(1));
        let mut p = request(kind, "first");
        queue(&repo, &mut h, &p).unwrap();
        if companion != "alone" {
            queue(&repo, &mut h, &request(companion, "level")).unwrap();
        }
        let payload = deferred(&db)["payload"].clone();
        finish(&db);
        let updates = drain(&repo, &mut h, false).unwrap();
        assert_eq!(updates.len(), 1);
        let v = &updates[0];
        assert_eq!(v["status"], "confirmation_required", "{v}");
        assert_eq!(v["payload"], payload);
        assert_eq!(v["committed_model"], "chosen");
        assert_eq!(v["committed_provider"], "old");
        assert_eq!(v["confirm_message"], "Check cost");
        assert!(v["confirm"].is_string());
        assert_eq!(v["confirm"], deferred(&db)["awaiting_confirm"]);
        assert!(reask_on_attach(&repo, &root()).unwrap());
        let asked = deferred(&db);
        let before = stored(&db);
        let n = usize::from(companion == "low");
        assert_eq!(count(&h, "commit"), n);
        match scenario {
            "skip" | "busy" => {
                if scenario == "busy" {
                    admit(&db, &target, "started", Some(2));
                }
                assert!(drain(&repo, &mut h, scenario == "busy").unwrap().is_empty());
                assert_eq!(h.times("model"), 1);
                assert_eq!(asked, deferred(&db));
                assert_eq!(before, stored(&db));
                return;
            }
            "reask" | "changed" => {
                if scenario == "changed" {
                    h.warnings[0]["kind"] = json!("context");
                }
                let repeat = drain(&repo, &mut h, true).unwrap();
                assert_eq!(h.times("model"), 2);
                assert_eq!(repeat[0]["status"], "confirmation_required");
                assert_eq!(repeat[0]["confirm"] == v["confirm"], scenario == "reask");
                assert_eq!(repeat[0]["confirm"], deferred(&db)["awaiting_confirm"]);
                assert_eq!(before, stored(&db));
                return;
            }
            "unguarded" => {
                h.warnings.clear();
                assert!(drain(&repo, &mut h, true).unwrap().is_empty())
            }
            "confirm" => {
                p["request_id"] = json!("confirmed");
                p["payload"] = payload;
                p["payload"]["confirm"] = v["confirm"].clone();
                p["expected_revision"] = json!(n);
                p["expected_generation"] = json!(n);
                let result = queue(&repo, &mut h, &p).unwrap();
                assert_eq!(result["revision"], n + 1);
                assert!(drain(&repo, &mut h, false).unwrap().is_empty())
            }
            _ => {
                admit(&db, &target, "started", Some(2));
                let mut next = request("inline", "replace");
                next["expected_revision"] = json!(n);
                next["expected_generation"] = json!(n);
                queue(&repo, &mut h, &next).unwrap();
                assert!(!reask_on_attach(&repo, &root()).unwrap());
                finish(&db);
                h.warnings.clear();
                drain(&repo, &mut h, false).unwrap();
            }
        }
        assert!(deferred(&db).is_null());
        assert_eq!(
            stored(&db)["model"],
            if scenario == "supersede" {
                json!("next")
            } else {
                v["target_model"].clone()
            }
        );
        assert_eq!(
            count(&h, "commit"),
            n + 1 + usize::from(companion == "persistent" && scenario != "supersede")
        );
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_alone_skip, 0, "model", "alone", "skip");
    case!(root_model_alone_reask, 0, "model", "alone", "reask");
    case!(root_model_alone_changed, 0, "model", "alone", "changed");
    case!(root_model_alone_unguarded, 0, "model", "alone", "unguarded");
    case!(root_model_alone_confirm, 0, "model", "alone", "confirm");
    case!(root_model_alone_supersede, 0, "model", "alone", "supersede");
    case!(root_model_alone_busy, 0, "model", "alone", "busy");
    case!(root_model_low_skip, 0, "model", "low", "skip");
    case!(root_model_low_reask, 0, "model", "low", "reask");
    case!(root_model_low_changed, 0, "model", "low", "changed");
    case!(root_model_low_unguarded, 0, "model", "low", "unguarded");
    case!(root_model_low_confirm, 0, "model", "low", "confirm");
    case!(root_model_low_supersede, 0, "model", "low", "supersede");
    case!(root_model_low_busy, 0, "model", "low", "busy");
    case!(root_model_persistent_skip, 0, "model", "persistent", "skip");
    case!(
        root_model_persistent_reask,
        0,
        "model",
        "persistent",
        "reask"
    );
    case!(
        root_model_persistent_changed,
        0,
        "model",
        "persistent",
        "changed"
    );
    case!(
        root_model_persistent_unguarded,
        0,
        "model",
        "persistent",
        "unguarded"
    );
    case!(
        root_model_persistent_confirm,
        0,
        "model",
        "persistent",
        "confirm"
    );
    case!(
        root_model_persistent_supersede,
        0,
        "model",
        "persistent",
        "supersede"
    );
    case!(root_model_persistent_busy, 0, "model", "persistent", "busy");
    case!(root_other_alone_skip, 0, "other", "alone", "skip");
    case!(root_other_alone_reask, 0, "other", "alone", "reask");
    case!(root_other_alone_changed, 0, "other", "alone", "changed");
    case!(root_other_alone_unguarded, 0, "other", "alone", "unguarded");
    case!(root_other_alone_confirm, 0, "other", "alone", "confirm");
    case!(root_other_alone_supersede, 0, "other", "alone", "supersede");
    case!(root_other_alone_busy, 0, "other", "alone", "busy");
    case!(root_other_low_skip, 0, "other", "low", "skip");
    case!(root_other_low_reask, 0, "other", "low", "reask");
    case!(root_other_low_changed, 0, "other", "low", "changed");
    case!(root_other_low_unguarded, 0, "other", "low", "unguarded");
    case!(root_other_low_confirm, 0, "other", "low", "confirm");
    case!(root_other_low_supersede, 0, "other", "low", "supersede");
    case!(root_other_low_busy, 0, "other", "low", "busy");
    case!(root_other_persistent_skip, 0, "other", "persistent", "skip");
    case!(
        root_other_persistent_reask,
        0,
        "other",
        "persistent",
        "reask"
    );
    case!(
        root_other_persistent_changed,
        0,
        "other",
        "persistent",
        "changed"
    );
    case!(
        root_other_persistent_unguarded,
        0,
        "other",
        "persistent",
        "unguarded"
    );
    case!(
        root_other_persistent_confirm,
        0,
        "other",
        "persistent",
        "confirm"
    );
    case!(
        root_other_persistent_supersede,
        0,
        "other",
        "persistent",
        "supersede"
    );
    case!(root_other_persistent_busy, 0, "other", "persistent", "busy");
    case!(root_inline_alone_skip, 0, "inline", "alone", "skip");
    case!(root_inline_alone_reask, 0, "inline", "alone", "reask");
    case!(root_inline_alone_changed, 0, "inline", "alone", "changed");
    case!(
        root_inline_alone_unguarded,
        0,
        "inline",
        "alone",
        "unguarded"
    );
    case!(root_inline_alone_confirm, 0, "inline", "alone", "confirm");
    case!(
        root_inline_alone_supersede,
        0,
        "inline",
        "alone",
        "supersede"
    );
    case!(root_inline_alone_busy, 0, "inline", "alone", "busy");
    case!(root_inline_low_skip, 0, "inline", "low", "skip");
    case!(root_inline_low_reask, 0, "inline", "low", "reask");
    case!(root_inline_low_changed, 0, "inline", "low", "changed");
    case!(root_inline_low_unguarded, 0, "inline", "low", "unguarded");
    case!(root_inline_low_confirm, 0, "inline", "low", "confirm");
    case!(root_inline_low_supersede, 0, "inline", "low", "supersede");
    case!(root_inline_low_busy, 0, "inline", "low", "busy");
    case!(
        root_inline_persistent_skip,
        0,
        "inline",
        "persistent",
        "skip"
    );
    case!(
        root_inline_persistent_reask,
        0,
        "inline",
        "persistent",
        "reask"
    );
    case!(
        root_inline_persistent_changed,
        0,
        "inline",
        "persistent",
        "changed"
    );
    case!(
        root_inline_persistent_unguarded,
        0,
        "inline",
        "persistent",
        "unguarded"
    );
    case!(
        root_inline_persistent_confirm,
        0,
        "inline",
        "persistent",
        "confirm"
    );
    case!(
        root_inline_persistent_supersede,
        0,
        "inline",
        "persistent",
        "supersede"
    );
    case!(
        root_inline_persistent_busy,
        0,
        "inline",
        "persistent",
        "busy"
    );
    case!(child_model_alone_skip, 1, "model", "alone", "skip");
    case!(child_model_alone_reask, 1, "model", "alone", "reask");
    case!(child_model_alone_changed, 1, "model", "alone", "changed");
    case!(
        child_model_alone_unguarded,
        1,
        "model",
        "alone",
        "unguarded"
    );
    case!(child_model_alone_confirm, 1, "model", "alone", "confirm");
    case!(
        child_model_alone_supersede,
        1,
        "model",
        "alone",
        "supersede"
    );
    case!(child_model_alone_busy, 1, "model", "alone", "busy");
    case!(child_model_low_skip, 1, "model", "low", "skip");
    case!(child_model_low_reask, 1, "model", "low", "reask");
    case!(child_model_low_changed, 1, "model", "low", "changed");
    case!(child_model_low_unguarded, 1, "model", "low", "unguarded");
    case!(child_model_low_confirm, 1, "model", "low", "confirm");
    case!(child_model_low_supersede, 1, "model", "low", "supersede");
    case!(child_model_low_busy, 1, "model", "low", "busy");
    case!(
        child_model_persistent_skip,
        1,
        "model",
        "persistent",
        "skip"
    );
    case!(
        child_model_persistent_reask,
        1,
        "model",
        "persistent",
        "reask"
    );
    case!(
        child_model_persistent_changed,
        1,
        "model",
        "persistent",
        "changed"
    );
    case!(
        child_model_persistent_unguarded,
        1,
        "model",
        "persistent",
        "unguarded"
    );
    case!(
        child_model_persistent_confirm,
        1,
        "model",
        "persistent",
        "confirm"
    );
    case!(
        child_model_persistent_supersede,
        1,
        "model",
        "persistent",
        "supersede"
    );
    case!(
        child_model_persistent_busy,
        1,
        "model",
        "persistent",
        "busy"
    );
    case!(child_other_alone_skip, 1, "other", "alone", "skip");
    case!(child_other_alone_reask, 1, "other", "alone", "reask");
    case!(child_other_alone_changed, 1, "other", "alone", "changed");
    case!(
        child_other_alone_unguarded,
        1,
        "other",
        "alone",
        "unguarded"
    );
    case!(child_other_alone_confirm, 1, "other", "alone", "confirm");
    case!(
        child_other_alone_supersede,
        1,
        "other",
        "alone",
        "supersede"
    );
    case!(child_other_alone_busy, 1, "other", "alone", "busy");
    case!(child_other_low_skip, 1, "other", "low", "skip");
    case!(child_other_low_reask, 1, "other", "low", "reask");
    case!(child_other_low_changed, 1, "other", "low", "changed");
    case!(child_other_low_unguarded, 1, "other", "low", "unguarded");
    case!(child_other_low_confirm, 1, "other", "low", "confirm");
    case!(child_other_low_supersede, 1, "other", "low", "supersede");
    case!(child_other_low_busy, 1, "other", "low", "busy");
    case!(
        child_other_persistent_skip,
        1,
        "other",
        "persistent",
        "skip"
    );
    case!(
        child_other_persistent_reask,
        1,
        "other",
        "persistent",
        "reask"
    );
    case!(
        child_other_persistent_changed,
        1,
        "other",
        "persistent",
        "changed"
    );
    case!(
        child_other_persistent_unguarded,
        1,
        "other",
        "persistent",
        "unguarded"
    );
    case!(
        child_other_persistent_confirm,
        1,
        "other",
        "persistent",
        "confirm"
    );
    case!(
        child_other_persistent_supersede,
        1,
        "other",
        "persistent",
        "supersede"
    );
    case!(
        child_other_persistent_busy,
        1,
        "other",
        "persistent",
        "busy"
    );
    case!(child_inline_alone_skip, 1, "inline", "alone", "skip");
    case!(child_inline_alone_reask, 1, "inline", "alone", "reask");
    case!(child_inline_alone_changed, 1, "inline", "alone", "changed");
    case!(
        child_inline_alone_unguarded,
        1,
        "inline",
        "alone",
        "unguarded"
    );
    case!(child_inline_alone_confirm, 1, "inline", "alone", "confirm");
    case!(
        child_inline_alone_supersede,
        1,
        "inline",
        "alone",
        "supersede"
    );
    case!(child_inline_alone_busy, 1, "inline", "alone", "busy");
    case!(child_inline_low_skip, 1, "inline", "low", "skip");
    case!(child_inline_low_reask, 1, "inline", "low", "reask");
    case!(child_inline_low_changed, 1, "inline", "low", "changed");
    case!(child_inline_low_unguarded, 1, "inline", "low", "unguarded");
    case!(child_inline_low_confirm, 1, "inline", "low", "confirm");
    case!(child_inline_low_supersede, 1, "inline", "low", "supersede");
    case!(child_inline_low_busy, 1, "inline", "low", "busy");
    case!(
        child_inline_persistent_skip,
        1,
        "inline",
        "persistent",
        "skip"
    );
    case!(
        child_inline_persistent_reask,
        1,
        "inline",
        "persistent",
        "reask"
    );
    case!(
        child_inline_persistent_changed,
        1,
        "inline",
        "persistent",
        "changed"
    );
    case!(
        child_inline_persistent_unguarded,
        1,
        "inline",
        "persistent",
        "unguarded"
    );
    case!(
        child_inline_persistent_confirm,
        1,
        "inline",
        "persistent",
        "confirm"
    );
    case!(
        child_inline_persistent_supersede,
        1,
        "inline",
        "persistent",
        "supersede"
    );
    case!(
        child_inline_persistent_busy,
        1,
        "inline",
        "persistent",
        "busy"
    );
    case!(grandchild_model_alone_skip, 2, "model", "alone", "skip");
    case!(grandchild_model_alone_reask, 2, "model", "alone", "reask");
    case!(
        grandchild_model_alone_changed,
        2,
        "model",
        "alone",
        "changed"
    );
    case!(
        grandchild_model_alone_unguarded,
        2,
        "model",
        "alone",
        "unguarded"
    );
    case!(
        grandchild_model_alone_confirm,
        2,
        "model",
        "alone",
        "confirm"
    );
    case!(
        grandchild_model_alone_supersede,
        2,
        "model",
        "alone",
        "supersede"
    );
    case!(grandchild_model_alone_busy, 2, "model", "alone", "busy");
    case!(grandchild_model_low_skip, 2, "model", "low", "skip");
    case!(grandchild_model_low_reask, 2, "model", "low", "reask");
    case!(grandchild_model_low_changed, 2, "model", "low", "changed");
    case!(
        grandchild_model_low_unguarded,
        2,
        "model",
        "low",
        "unguarded"
    );
    case!(grandchild_model_low_confirm, 2, "model", "low", "confirm");
    case!(
        grandchild_model_low_supersede,
        2,
        "model",
        "low",
        "supersede"
    );
    case!(grandchild_model_low_busy, 2, "model", "low", "busy");
    case!(
        grandchild_model_persistent_skip,
        2,
        "model",
        "persistent",
        "skip"
    );
    case!(
        grandchild_model_persistent_reask,
        2,
        "model",
        "persistent",
        "reask"
    );
    case!(
        grandchild_model_persistent_changed,
        2,
        "model",
        "persistent",
        "changed"
    );
    case!(
        grandchild_model_persistent_unguarded,
        2,
        "model",
        "persistent",
        "unguarded"
    );
    case!(
        grandchild_model_persistent_confirm,
        2,
        "model",
        "persistent",
        "confirm"
    );
    case!(
        grandchild_model_persistent_supersede,
        2,
        "model",
        "persistent",
        "supersede"
    );
    case!(
        grandchild_model_persistent_busy,
        2,
        "model",
        "persistent",
        "busy"
    );
    case!(grandchild_other_alone_skip, 2, "other", "alone", "skip");
    case!(grandchild_other_alone_reask, 2, "other", "alone", "reask");
    case!(
        grandchild_other_alone_changed,
        2,
        "other",
        "alone",
        "changed"
    );
    case!(
        grandchild_other_alone_unguarded,
        2,
        "other",
        "alone",
        "unguarded"
    );
    case!(
        grandchild_other_alone_confirm,
        2,
        "other",
        "alone",
        "confirm"
    );
    case!(
        grandchild_other_alone_supersede,
        2,
        "other",
        "alone",
        "supersede"
    );
    case!(grandchild_other_alone_busy, 2, "other", "alone", "busy");
    case!(grandchild_other_low_skip, 2, "other", "low", "skip");
    case!(grandchild_other_low_reask, 2, "other", "low", "reask");
    case!(grandchild_other_low_changed, 2, "other", "low", "changed");
    case!(
        grandchild_other_low_unguarded,
        2,
        "other",
        "low",
        "unguarded"
    );
    case!(grandchild_other_low_confirm, 2, "other", "low", "confirm");
    case!(
        grandchild_other_low_supersede,
        2,
        "other",
        "low",
        "supersede"
    );
    case!(grandchild_other_low_busy, 2, "other", "low", "busy");
    case!(
        grandchild_other_persistent_skip,
        2,
        "other",
        "persistent",
        "skip"
    );
    case!(
        grandchild_other_persistent_reask,
        2,
        "other",
        "persistent",
        "reask"
    );
    case!(
        grandchild_other_persistent_changed,
        2,
        "other",
        "persistent",
        "changed"
    );
    case!(
        grandchild_other_persistent_unguarded,
        2,
        "other",
        "persistent",
        "unguarded"
    );
    case!(
        grandchild_other_persistent_confirm,
        2,
        "other",
        "persistent",
        "confirm"
    );
    case!(
        grandchild_other_persistent_supersede,
        2,
        "other",
        "persistent",
        "supersede"
    );
    case!(
        grandchild_other_persistent_busy,
        2,
        "other",
        "persistent",
        "busy"
    );
    case!(grandchild_inline_alone_skip, 2, "inline", "alone", "skip");
    case!(grandchild_inline_alone_reask, 2, "inline", "alone", "reask");
    case!(
        grandchild_inline_alone_changed,
        2,
        "inline",
        "alone",
        "changed"
    );
    case!(
        grandchild_inline_alone_unguarded,
        2,
        "inline",
        "alone",
        "unguarded"
    );
    case!(
        grandchild_inline_alone_confirm,
        2,
        "inline",
        "alone",
        "confirm"
    );
    case!(
        grandchild_inline_alone_supersede,
        2,
        "inline",
        "alone",
        "supersede"
    );
    case!(grandchild_inline_alone_busy, 2, "inline", "alone", "busy");
    case!(grandchild_inline_low_skip, 2, "inline", "low", "skip");
    case!(grandchild_inline_low_reask, 2, "inline", "low", "reask");
    case!(grandchild_inline_low_changed, 2, "inline", "low", "changed");
    case!(
        grandchild_inline_low_unguarded,
        2,
        "inline",
        "low",
        "unguarded"
    );
    case!(grandchild_inline_low_confirm, 2, "inline", "low", "confirm");
    case!(
        grandchild_inline_low_supersede,
        2,
        "inline",
        "low",
        "supersede"
    );
    case!(grandchild_inline_low_busy, 2, "inline", "low", "busy");
    case!(
        grandchild_inline_persistent_skip,
        2,
        "inline",
        "persistent",
        "skip"
    );
    case!(
        grandchild_inline_persistent_reask,
        2,
        "inline",
        "persistent",
        "reask"
    );
    case!(
        grandchild_inline_persistent_changed,
        2,
        "inline",
        "persistent",
        "changed"
    );
    case!(
        grandchild_inline_persistent_unguarded,
        2,
        "inline",
        "persistent",
        "unguarded"
    );
    case!(
        grandchild_inline_persistent_confirm,
        2,
        "inline",
        "persistent",
        "confirm"
    );
    case!(
        grandchild_inline_persistent_supersede,
        2,
        "inline",
        "persistent",
        "supersede"
    );
    case!(
        grandchild_inline_persistent_busy,
        2,
        "inline",
        "persistent",
        "busy"
    );
}
mod rejected {
    use super::*;
    fn check(depth: usize, kind: &str, failure: &str) {
        let (db, repo, target) = ready(depth, "acp", false);
        let mut h = Owner::default();
        admit(&db, &target, "started", Some(1));
        let p = request(kind, "first");
        queue(&repo, &mut h, &p).unwrap();
        queue(&repo, &mut h, &request("persistent", "level")).unwrap();
        finish(&db);
        match failure {
            "resolve" => h.fail = "model",
            "missing" => h.route = Some(json!({})),
            "unsafe" => {
                h.route = Some(
                    json!({"new_model":"bad","target_provider":"remote","base_url":"https://x.invalid/?secret"}),
                )
            }
            _ => h.route = Some(json!({"new_model":"bad","target_provider":"nous"})),
        }
        let before = stored(&db);
        let v = drain(&repo, &mut h, false).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["target_model"], p["payload"]["model"]);
        assert_eq!(v[0]["model"], "chosen");
        assert_eq!(v[0]["provider"], "old");
        assert_eq!(v[0]["status"], "refused");
        assert_eq!(
            v[0]["reason"],
            if failure == "resolve" {
                "runtime_coordination_required"
            } else {
                "model_resolution_failed"
            }
        );
        assert!(!v[0].to_string().contains("secret"));
        assert_eq!(stored(&db), before);
        assert_eq!(count(&h, "update"), 1);
        assert!(deferred(&db).is_null());
        assert_eq!(h.times("support"), 0);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_model_resolve, 0, "model", "resolve");
    case!(root_model_missing, 0, "model", "missing");
    case!(root_model_unsafe, 0, "model", "unsafe");
    case!(root_model_blocked, 0, "model", "blocked");
    case!(root_other_resolve, 0, "other", "resolve");
    case!(root_other_missing, 0, "other", "missing");
    case!(root_other_unsafe, 0, "other", "unsafe");
    case!(root_other_blocked, 0, "other", "blocked");
    case!(root_inline_resolve, 0, "inline", "resolve");
    case!(root_inline_missing, 0, "inline", "missing");
    case!(root_inline_unsafe, 0, "inline", "unsafe");
    case!(root_inline_blocked, 0, "inline", "blocked");
    case!(root_reset_resolve, 0, "reset", "resolve");
    case!(root_reset_missing, 0, "reset", "missing");
    case!(root_reset_unsafe, 0, "reset", "unsafe");
    case!(root_reset_blocked, 0, "reset", "blocked");
    case!(child_model_resolve, 1, "model", "resolve");
    case!(child_model_missing, 1, "model", "missing");
    case!(child_model_unsafe, 1, "model", "unsafe");
    case!(child_model_blocked, 1, "model", "blocked");
    case!(child_other_resolve, 1, "other", "resolve");
    case!(child_other_missing, 1, "other", "missing");
    case!(child_other_unsafe, 1, "other", "unsafe");
    case!(child_other_blocked, 1, "other", "blocked");
    case!(child_inline_resolve, 1, "inline", "resolve");
    case!(child_inline_missing, 1, "inline", "missing");
    case!(child_inline_unsafe, 1, "inline", "unsafe");
    case!(child_inline_blocked, 1, "inline", "blocked");
    case!(child_reset_resolve, 1, "reset", "resolve");
    case!(child_reset_missing, 1, "reset", "missing");
    case!(child_reset_unsafe, 1, "reset", "unsafe");
    case!(child_reset_blocked, 1, "reset", "blocked");
    case!(grandchild_model_resolve, 2, "model", "resolve");
    case!(grandchild_model_missing, 2, "model", "missing");
    case!(grandchild_model_unsafe, 2, "model", "unsafe");
    case!(grandchild_model_blocked, 2, "model", "blocked");
    case!(grandchild_other_resolve, 2, "other", "resolve");
    case!(grandchild_other_missing, 2, "other", "missing");
    case!(grandchild_other_unsafe, 2, "other", "unsafe");
    case!(grandchild_other_blocked, 2, "other", "blocked");
    case!(grandchild_inline_resolve, 2, "inline", "resolve");
    case!(grandchild_inline_missing, 2, "inline", "missing");
    case!(grandchild_inline_unsafe, 2, "inline", "unsafe");
    case!(grandchild_inline_blocked, 2, "inline", "blocked");
    case!(grandchild_reset_resolve, 2, "reset", "resolve");
    case!(grandchild_reset_missing, 2, "reset", "missing");
    case!(grandchild_reset_unsafe, 2, "reset", "unsafe");
    case!(grandchild_reset_blocked, 2, "reset", "blocked");
}
