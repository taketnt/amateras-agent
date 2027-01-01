#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/reset.rs"]
pub mod reset;
use compaction::*;
mod preview {
    use super::*;
    fn check(depth: usize, n: usize, kind: &str) {
        use client::SessionRuntimeRepository;
        let (db, repo, target) = setup(depth, false, n);
        let mut h = Engine {
            action: "fail",
            ..Default::default()
        };
        let (options, keep) = match kind {
            "typed" => (json!({"preview":true}), 0),
            "full" => (json!({"focus":"--preview"}), 0),
            "here" => (json!({"focus":"here --preview"}), 2),
            "here_one" => (json!({"focus":"--preview here 1"}), 1),
            "up_to" => (json!({"focus":"up to here 3 --preview"}), 3),
            "keep" => (json!({"focus":"-k 1 --preview"}), 1),
            "eq" => (json!({"focus":"--keep=4 --preview"}), 4),
            "dry" => (json!({"focus":"--dry-run --keep 2"}), 2),
            "uppercase" => (json!({"focus":"--DRYRUN HERE 4"}), 4),
            "negative" => (json!({"focus":"here -5 --preview"}), 1),
            "oversized" => (json!({"focus":"--keep=200 --preview"}), 100),
            "decimal" => (json!({"focus":"here ３ --preview"}), 3),
            "topic" => (json!({"focus":"--preview   引き継ぎ  注意"}), 0),
            _ => (
                json!({"partial":true,"preview":true,"keep_last":1,"focus":"here"}),
                1,
            ),
        };
        let before = rows(&db, &target);
        let rev = counters(&db, &target);
        let reply = run(&repo, &mut h, &request(options)).unwrap();
        let tail = if n > keep { keep * 2 } else { 0 };
        assert_eq!(reply["status"], "preview");
        assert_eq!(reply["operation"], "compress");
        assert_eq!(reply["session_id"], root());
        assert_eq!(reply["message_count"], n * 2);
        assert_eq!(reply["head_count"], 2 * n - tail);
        assert_eq!(reply["tail_count"], tail);
        let lines = reply["lines"].as_array().unwrap();
        assert!(lines[1]
            .as_str()
            .unwrap()
            .contains(&format!("~{} tokens", 24 * n)));
        if keep > 0 {
            assert!(lines[2].as_str().unwrap().starts_with("Boundary:"))
        }
        if kind == "topic" {
            assert_eq!(lines[2], "Focus topic: \"引き継ぎ 注意\"")
        }
        if kind == "explicit" {
            assert_eq!(lines[3], "Focus topic: \"here\"")
        }
        assert_eq!(*h.estimates.borrow(), [2 * n]);
        assert!(h.target.borrow().is_empty() && h.events.is_empty());
        assert_eq!(rows(&db, &target), before);
        assert_eq!(counters(&db, &target), rev);
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_empty_typed, 0, 0, "typed");
    case!(root_empty_full, 0, 0, "full");
    case!(root_empty_here, 0, 0, "here");
    case!(root_empty_here_one, 0, 0, "here_one");
    case!(root_empty_up_to, 0, 0, "up_to");
    case!(root_empty_keep, 0, 0, "keep");
    case!(root_empty_eq, 0, 0, "eq");
    case!(root_empty_dry, 0, 0, "dry");
    case!(root_empty_uppercase, 0, 0, "uppercase");
    case!(root_empty_negative, 0, 0, "negative");
    case!(root_empty_oversized, 0, 0, "oversized");
    case!(root_empty_decimal, 0, 0, "decimal");
    case!(root_empty_topic, 0, 0, "topic");
    case!(root_empty_explicit, 0, 0, "explicit");
    case!(root_single_typed, 0, 1, "typed");
    case!(root_single_full, 0, 1, "full");
    case!(root_single_here, 0, 1, "here");
    case!(root_single_here_one, 0, 1, "here_one");
    case!(root_single_up_to, 0, 1, "up_to");
    case!(root_single_keep, 0, 1, "keep");
    case!(root_single_eq, 0, 1, "eq");
    case!(root_single_dry, 0, 1, "dry");
    case!(root_single_uppercase, 0, 1, "uppercase");
    case!(root_single_negative, 0, 1, "negative");
    case!(root_single_oversized, 0, 1, "oversized");
    case!(root_single_decimal, 0, 1, "decimal");
    case!(root_single_topic, 0, 1, "topic");
    case!(root_single_explicit, 0, 1, "explicit");
    case!(root_short_typed, 0, 2, "typed");
    case!(root_short_full, 0, 2, "full");
    case!(root_short_here, 0, 2, "here");
    case!(root_short_here_one, 0, 2, "here_one");
    case!(root_short_up_to, 0, 2, "up_to");
    case!(root_short_keep, 0, 2, "keep");
    case!(root_short_eq, 0, 2, "eq");
    case!(root_short_dry, 0, 2, "dry");
    case!(root_short_uppercase, 0, 2, "uppercase");
    case!(root_short_negative, 0, 2, "negative");
    case!(root_short_oversized, 0, 2, "oversized");
    case!(root_short_decimal, 0, 2, "decimal");
    case!(root_short_topic, 0, 2, "topic");
    case!(root_short_explicit, 0, 2, "explicit");
    case!(root_long_typed, 0, 5, "typed");
    case!(root_long_full, 0, 5, "full");
    case!(root_long_here, 0, 5, "here");
    case!(root_long_here_one, 0, 5, "here_one");
    case!(root_long_up_to, 0, 5, "up_to");
    case!(root_long_keep, 0, 5, "keep");
    case!(root_long_eq, 0, 5, "eq");
    case!(root_long_dry, 0, 5, "dry");
    case!(root_long_uppercase, 0, 5, "uppercase");
    case!(root_long_negative, 0, 5, "negative");
    case!(root_long_oversized, 0, 5, "oversized");
    case!(root_long_decimal, 0, 5, "decimal");
    case!(root_long_topic, 0, 5, "topic");
    case!(root_long_explicit, 0, 5, "explicit");
    case!(child_empty_typed, 1, 0, "typed");
    case!(child_empty_full, 1, 0, "full");
    case!(child_empty_here, 1, 0, "here");
    case!(child_empty_here_one, 1, 0, "here_one");
    case!(child_empty_up_to, 1, 0, "up_to");
    case!(child_empty_keep, 1, 0, "keep");
    case!(child_empty_eq, 1, 0, "eq");
    case!(child_empty_dry, 1, 0, "dry");
    case!(child_empty_uppercase, 1, 0, "uppercase");
    case!(child_empty_negative, 1, 0, "negative");
    case!(child_empty_oversized, 1, 0, "oversized");
    case!(child_empty_decimal, 1, 0, "decimal");
    case!(child_empty_topic, 1, 0, "topic");
    case!(child_empty_explicit, 1, 0, "explicit");
    case!(child_single_typed, 1, 1, "typed");
    case!(child_single_full, 1, 1, "full");
    case!(child_single_here, 1, 1, "here");
    case!(child_single_here_one, 1, 1, "here_one");
    case!(child_single_up_to, 1, 1, "up_to");
    case!(child_single_keep, 1, 1, "keep");
    case!(child_single_eq, 1, 1, "eq");
    case!(child_single_dry, 1, 1, "dry");
    case!(child_single_uppercase, 1, 1, "uppercase");
    case!(child_single_negative, 1, 1, "negative");
    case!(child_single_oversized, 1, 1, "oversized");
    case!(child_single_decimal, 1, 1, "decimal");
    case!(child_single_topic, 1, 1, "topic");
    case!(child_single_explicit, 1, 1, "explicit");
    case!(child_short_typed, 1, 2, "typed");
    case!(child_short_full, 1, 2, "full");
    case!(child_short_here, 1, 2, "here");
    case!(child_short_here_one, 1, 2, "here_one");
    case!(child_short_up_to, 1, 2, "up_to");
    case!(child_short_keep, 1, 2, "keep");
    case!(child_short_eq, 1, 2, "eq");
    case!(child_short_dry, 1, 2, "dry");
    case!(child_short_uppercase, 1, 2, "uppercase");
    case!(child_short_negative, 1, 2, "negative");
    case!(child_short_oversized, 1, 2, "oversized");
    case!(child_short_decimal, 1, 2, "decimal");
    case!(child_short_topic, 1, 2, "topic");
    case!(child_short_explicit, 1, 2, "explicit");
    case!(child_long_typed, 1, 5, "typed");
    case!(child_long_full, 1, 5, "full");
    case!(child_long_here, 1, 5, "here");
    case!(child_long_here_one, 1, 5, "here_one");
    case!(child_long_up_to, 1, 5, "up_to");
    case!(child_long_keep, 1, 5, "keep");
    case!(child_long_eq, 1, 5, "eq");
    case!(child_long_dry, 1, 5, "dry");
    case!(child_long_uppercase, 1, 5, "uppercase");
    case!(child_long_negative, 1, 5, "negative");
    case!(child_long_oversized, 1, 5, "oversized");
    case!(child_long_decimal, 1, 5, "decimal");
    case!(child_long_topic, 1, 5, "topic");
    case!(child_long_explicit, 1, 5, "explicit");
    case!(grandchild_empty_typed, 2, 0, "typed");
    case!(grandchild_empty_full, 2, 0, "full");
    case!(grandchild_empty_here, 2, 0, "here");
    case!(grandchild_empty_here_one, 2, 0, "here_one");
    case!(grandchild_empty_up_to, 2, 0, "up_to");
    case!(grandchild_empty_keep, 2, 0, "keep");
    case!(grandchild_empty_eq, 2, 0, "eq");
    case!(grandchild_empty_dry, 2, 0, "dry");
    case!(grandchild_empty_uppercase, 2, 0, "uppercase");
    case!(grandchild_empty_negative, 2, 0, "negative");
    case!(grandchild_empty_oversized, 2, 0, "oversized");
    case!(grandchild_empty_decimal, 2, 0, "decimal");
    case!(grandchild_empty_topic, 2, 0, "topic");
    case!(grandchild_empty_explicit, 2, 0, "explicit");
    case!(grandchild_single_typed, 2, 1, "typed");
    case!(grandchild_single_full, 2, 1, "full");
    case!(grandchild_single_here, 2, 1, "here");
    case!(grandchild_single_here_one, 2, 1, "here_one");
    case!(grandchild_single_up_to, 2, 1, "up_to");
    case!(grandchild_single_keep, 2, 1, "keep");
    case!(grandchild_single_eq, 2, 1, "eq");
    case!(grandchild_single_dry, 2, 1, "dry");
    case!(grandchild_single_uppercase, 2, 1, "uppercase");
    case!(grandchild_single_negative, 2, 1, "negative");
    case!(grandchild_single_oversized, 2, 1, "oversized");
    case!(grandchild_single_decimal, 2, 1, "decimal");
    case!(grandchild_single_topic, 2, 1, "topic");
    case!(grandchild_single_explicit, 2, 1, "explicit");
    case!(grandchild_short_typed, 2, 2, "typed");
    case!(grandchild_short_full, 2, 2, "full");
    case!(grandchild_short_here, 2, 2, "here");
    case!(grandchild_short_here_one, 2, 2, "here_one");
    case!(grandchild_short_up_to, 2, 2, "up_to");
    case!(grandchild_short_keep, 2, 2, "keep");
    case!(grandchild_short_eq, 2, 2, "eq");
    case!(grandchild_short_dry, 2, 2, "dry");
    case!(grandchild_short_uppercase, 2, 2, "uppercase");
    case!(grandchild_short_negative, 2, 2, "negative");
    case!(grandchild_short_oversized, 2, 2, "oversized");
    case!(grandchild_short_decimal, 2, 2, "decimal");
    case!(grandchild_short_topic, 2, 2, "topic");
    case!(grandchild_short_explicit, 2, 2, "explicit");
    case!(grandchild_long_typed, 2, 5, "typed");
    case!(grandchild_long_full, 2, 5, "full");
    case!(grandchild_long_here, 2, 5, "here");
    case!(grandchild_long_here_one, 2, 5, "here_one");
    case!(grandchild_long_up_to, 2, 5, "up_to");
    case!(grandchild_long_keep, 2, 5, "keep");
    case!(grandchild_long_eq, 2, 5, "eq");
    case!(grandchild_long_dry, 2, 5, "dry");
    case!(grandchild_long_uppercase, 2, 5, "uppercase");
    case!(grandchild_long_negative, 2, 5, "negative");
    case!(grandchild_long_oversized, 2, 5, "oversized");
    case!(grandchild_long_decimal, 2, 5, "decimal");
    case!(grandchild_long_topic, 2, 5, "topic");
    case!(grandchild_long_explicit, 2, 5, "explicit");
}
mod unchanged {
    use super::*;
    fn check(depth: usize, action: &'static str, shape: &str) {
        use client::SessionRuntimeRepository;
        let (db, repo, target) = setup(depth, true, 4);
        let mut h = Engine {
            action,
            ..Default::default()
        };
        let options = match shape {
            "full" => json!({}),
            "partial" => json!({"partial":true,"keep_last":2}),
            _ => json!({"focus":"何を  残す"}),
        };
        let p = request(options);
        let before = rows(&db, &target);
        let reply = run(&repo, &mut h, &p);
        if action == "fail" {
            assert_eq!(reply.unwrap_err().reason, "provider_failed")
        } else {
            let v = reply.unwrap();
            assert_eq!(v["status"], "noop");
            assert_eq!(
                v["summary"],
                json!({"before_tokens":96,"after_tokens":96,"messages_removed":0})
            );
        }
        assert_eq!(h.events, ["release"]);
        assert_eq!(
            h.head.borrow().len(),
            if shape == "partial" { 4 } else { 8 }
        );
        assert_eq!(
            h.focus.borrow().as_deref(),
            (shape == "focus").then_some("何を 残す")
        );
        assert_eq!(rows(&db, &target), before);
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap())
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_noop_full, 0, "noop", "full");
    case!(root_noop_partial, 0, "noop", "partial");
    case!(root_noop_focus, 0, "noop", "focus");
    case!(root_plain_full, 0, "plain", "full");
    case!(root_plain_partial, 0, "plain", "partial");
    case!(root_plain_focus, 0, "plain", "focus");
    case!(root_fail_full, 0, "fail", "full");
    case!(root_fail_partial, 0, "fail", "partial");
    case!(root_fail_focus, 0, "fail", "focus");
    case!(child_noop_full, 1, "noop", "full");
    case!(child_noop_partial, 1, "noop", "partial");
    case!(child_noop_focus, 1, "noop", "focus");
    case!(child_plain_full, 1, "plain", "full");
    case!(child_plain_partial, 1, "plain", "partial");
    case!(child_plain_focus, 1, "plain", "focus");
    case!(child_fail_full, 1, "fail", "full");
    case!(child_fail_partial, 1, "fail", "partial");
    case!(child_fail_focus, 1, "fail", "focus");
    case!(grandchild_noop_full, 2, "noop", "full");
    case!(grandchild_noop_partial, 2, "noop", "partial");
    case!(grandchild_noop_focus, 2, "noop", "focus");
    case!(grandchild_plain_full, 2, "plain", "full");
    case!(grandchild_plain_partial, 2, "plain", "partial");
    case!(grandchild_plain_focus, 2, "plain", "focus");
    case!(grandchild_fail_full, 2, "fail", "full");
    case!(grandchild_fail_partial, 2, "fail", "partial");
    case!(grandchild_fail_focus, 2, "fail", "focus");
}
