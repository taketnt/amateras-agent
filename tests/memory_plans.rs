use amateras_agent::tools::memory_tool_store::*;
use serde_json::{json, Value};
fn preview(op: Value) -> Value {
    LiveEntries::default()
        .preview(&op, |_| Ok(vec!["alpha beta".into()]))
        .unwrap()
        .remove(0)
}
fn plan(mut op: Value) -> Result<MemoryPlan, String> {
    op["target"] = "memory".into();
    plan_pending(&op, &["alpha beta".into()], 80)
}
fn batch(ops: Value) -> Value {
    json!({"target":"memory","action":"batch","operations":ops})
}

mod storage {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(json!(parse_entries("")), json!([]))
    }
    #[test]
    fn space() {
        assert_eq!(json!(parse_entries("  ")), json!([]))
    }
    #[test]
    fn bare() {
        assert_eq!(json!(parse_entries("§")), json!(["§"]))
    }
    #[test]
    fn separator() {
        assert_eq!(json!(parse_entries("a\n§\nb")), json!(["a", "b"]))
    }
    #[test]
    fn cr() {
        assert_eq!(json!(parse_entries("a\r§\rb")), json!(["a", "b"]))
    }
    #[test]
    fn mixed() {
        assert_eq!(json!(parse_entries("a\r\nb\rc")), json!(["a\nb\nc"]))
    }
    #[test]
    fn strip() {
        assert_eq!(
            json!(parse_entries(" こんにちは \n§\n b ")),
            json!(["こんにちは", "b"])
        )
    }
    #[test]
    fn inline() {
        assert_eq!(json!(parse_entries("a § b")), json!(["a § b"]))
    }
    #[test]
    fn empty_entry() {
        assert_eq!(json!(parse_entries("\n§\n \n§\nx")), json!(["x"]))
    }
    #[test]
    fn duplicates() {
        assert_eq!(json!(parse_entries("a\n§\na")), json!(["a", "a"]))
    }
}

mod preview_fields {
    use super::*;
    #[test]
    fn add() {
        let v = preview(json!({"action":"add","content":" hi "}));
        assert_eq!(v["before"], json!(null));
        assert_eq!(v["after"], json!("hi"));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn remove() {
        let v = preview(json!({"action":"remove","matched_entry":"alpha beta"}));
        assert_eq!(v["before"], json!("alpha beta"));
        assert_eq!(v["after"], json!(null));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn stale() {
        let v = preview(json!({"action":"remove","matched_entry":"old"}));
        assert_eq!(v["before"], json!("old"));
        assert_eq!(v["after"], json!(null));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], true)
    }
    #[test]
    fn unbound() {
        let v = preview(json!({"action":"remove","old_text":"beta"}));
        assert_eq!(v["before"], json!("beta"));
        assert_eq!(v["after"], json!(null));
        assert_eq!(v["pinned"], false);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn replace() {
        let v = preview(json!({"action":"replace","matched_entry":"alpha beta","content":" new "}));
        assert_eq!(v["before"], json!("alpha beta"));
        assert_eq!(v["after"], json!("new"));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn alias() {
        let v = preview(json!({"action":"replace","old_text":"x","new_text":"b"}));
        assert_eq!(v["before"], json!("x"));
        assert_eq!(v["after"], json!("b"));
        assert_eq!(v["pinned"], false);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn patch() {
        let v = preview(
            json!({"action":"patch","matched_entry":"alpha beta","old_text":"beta","new_text":"gamma"}),
        );
        assert_eq!(v["before"], json!("alpha beta"));
        assert_eq!(v["after"], json!("alpha gamma"));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn fallback() {
        let v = preview(json!({"action":"patch","old_text":"x","content":"y"}));
        assert_eq!(v["before"], json!("x"));
        assert_eq!(v["after"], json!("y"));
        assert_eq!(v["pinned"], false);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn malformed() {
        let v = preview(json!({"action":"add","content":["a","b"]}));
        assert_eq!(v["before"], json!(null));
        assert_eq!(v["after"], json!("a\nb"));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn unknown() {
        let v = preview(json!({"action":"other","content":"x"}));
        assert_eq!(v["before"], json!("x"));
        assert_eq!(v["after"], json!("x"));
        assert_eq!(v["pinned"], false);
        assert_eq!(v["stale"], false)
    }
    #[test]
    fn stale_patch() {
        let v =
            preview(json!({"action":"patch","matched_entry":"old","old_text":"o","content":"g"}));
        assert_eq!(v["before"], json!("old"));
        assert_eq!(v["after"], json!("gld"));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], true)
    }
    #[test]
    fn unicode() {
        let v = preview(
            json!({"action":"patch","matched_entry":"猫です","old_text":"猫","content":"犬"}),
        );
        assert_eq!(v["before"], json!("猫です"));
        assert_eq!(v["after"], json!("犬です"));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], true)
    }
    #[test]
    fn overlap() {
        let v =
            preview(json!({"action":"patch","matched_entry":"aaa","old_text":"aa","content":"x"}));
        assert_eq!(v["before"], json!("aaa"));
        assert_eq!(v["after"], json!("aaa"));
        assert_eq!(v["pinned"], true);
        assert_eq!(v["stale"], true)
    }
}

mod reject {
    use super::*;
    #[test]
    fn empty() {
        assert!(plan(json!({})).is_err())
    }
    #[test]
    fn unknown() {
        assert!(plan(json!({"action":"x"})).is_err())
    }
    #[test]
    fn missing_content() {
        assert!(plan(json!({"action":"add"})).is_err())
    }
    #[test]
    fn blank() {
        assert!(plan(json!({"action":"add","content":" "})).is_err())
    }
    #[test]
    fn invisible() {
        assert!(plan(json!({"action":"add","content":"a\u{200B}b"})).is_err())
    }
    #[test]
    fn separator() {
        assert!(plan(json!({"action":"add","content":"a\r§\rb"})).is_err())
    }
    #[test]
    fn empty_batch() {
        assert!(plan(json!({"action":"batch","operations":[]})).is_err())
    }
    #[test]
    fn wrong_batch() {
        assert!(plan(json!({"action":"batch","operations":1})).is_err())
    }
    #[test]
    fn invalid_op() {
        assert!(plan(json!({"action":"batch","operations":[true]})).is_err())
    }
    #[test]
    fn mixed() {
        assert!(plan(
            json!({"action":"batch","operations":[{"action":"add","content":"x","target":"user"}]})
        )
        .is_err())
    }
    #[test]
    fn list() {
        assert!(plan(json!({"action":"add","content":["text"]})).is_err())
    }
    #[test]
    fn null_pin() {
        assert!(plan(json!({"action":"remove","matched_entry":null})).is_err())
    }
    #[test]
    fn number() {
        assert!(plan(json!({"action":"patch","matched_entry":2})).is_err())
    }
    #[test]
    fn missing_span() {
        assert!(plan(
            json!({"action":"patch","matched_entry":"alpha beta","old_text":"z","new_text":"X"})
        )
        .is_err())
    }
    #[test]
    fn empty_span() {
        assert!(plan(
            json!({"action":"patch","matched_entry":"alpha beta","old_text":"","new_text":"X"})
        )
        .is_err())
    }
    #[test]
    fn no_change() {
        assert!(plan(json!({"action":"patch","matched_entry":"alpha beta","old_text":"beta","content":"beta"})).is_err())
    }
    #[test]
    fn repeat() {
        assert!(plan(
            json!({"action":"patch","matched_entry":"alpha beta","old_text":"a","content":"b"})
        )
        .is_err())
    }
    #[test]
    fn patch_scan() {
        assert!(plan(
            json!({"action":"patch","matched_entry":"alpha beta","old_text":"beta","content":"\u{200B}"})
        )
        .is_err())
    }
    #[test]
    fn replace_empty() {
        assert!(
            plan(json!({"action":"replace","matched_entry":"alpha beta","content":" "})).is_err()
        )
    }
    #[test]
    fn non_string() {
        assert!(plan(json!({"action":"add","new_text":5})).is_err())
    }
}

mod patch {
    use super::*;
    #[test]
    fn unpinned() {
        let mut op = json!({"action":"patch","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        assert!(plan(op).unwrap_err().contains("Unpinned"))
    }
    #[test]
    fn stale() {
        let mut op = json!({"action":"patch","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["matched_entry"] = "beta".into();
        assert!(plan(op).unwrap_err().contains("changed"))
    }
    #[test]
    fn current() {
        let mut op = json!({"action":"patch","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["matched_entry"] = "alpha beta".into();
        assert_eq!(json!(plan(op).unwrap().entries), json!(["alpha new"]))
    }
    #[test]
    fn invalid_target() {
        let mut op = json!({"action":"patch","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["target"] = "other".into();
        assert!(plan_pending(&op, &[], 80).is_err())
    }
}

mod remove {
    use super::*;
    #[test]
    fn unpinned() {
        let mut op = json!({"action":"remove","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        assert!(plan(op).unwrap_err().contains("Unpinned"))
    }
    #[test]
    fn stale() {
        let mut op = json!({"action":"remove","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["matched_entry"] = "beta".into();
        assert!(plan(op).unwrap_err().contains("changed"))
    }
    #[test]
    fn current() {
        let mut op = json!({"action":"remove","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["matched_entry"] = "alpha beta".into();
        assert_eq!(json!(plan(op).unwrap().entries), json!([]))
    }
    #[test]
    fn invalid_target() {
        let mut op = json!({"action":"remove","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["target"] = "other".into();
        assert!(plan_pending(&op, &[], 80).is_err())
    }
}

mod replace {
    use super::*;
    #[test]
    fn unpinned() {
        let mut op = json!({"action":"replace","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        assert!(plan(op).unwrap_err().contains("Unpinned"))
    }
    #[test]
    fn stale() {
        let mut op = json!({"action":"replace","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["matched_entry"] = "beta".into();
        assert!(plan(op).unwrap_err().contains("changed"))
    }
    #[test]
    fn current() {
        let mut op = json!({"action":"replace","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["matched_entry"] = "alpha beta".into();
        assert_eq!(json!(plan(op).unwrap().entries), json!(["new"]))
    }
    #[test]
    fn invalid_target() {
        let mut op = json!({"action":"replace","old_text":"beta","content":"new"});
        op["target"] = "memory".into();
        op["target"] = "other".into();
        assert!(plan_pending(&op, &[], 80).is_err())
    }
}

mod transaction {
    use super::*;
    #[test]
    fn dedup() {
        let p = plan(json!({"action":"add","content":"alpha beta"})).unwrap();
        assert_eq!(p.unchanged, [1]);
        assert_eq!(p.characters, 10)
    }
    #[test]
    fn limit() {
        let p = json!({"action":"add","content":"猫","target":"user"});
        assert_eq!(plan_pending(&p, &[], 1).unwrap().characters, 1);
        assert!(plan_pending(&p, &[], 0).is_err())
    }
    #[test]
    fn delimiters() {
        let p = plan(json!({"action":"add","content":"z"})).unwrap();
        assert_eq!(p.characters, 14)
    }
    #[test]
    fn late_remove() {
        let p = batch(
            json!([{"action":"add","content":"z"},{"action":"remove","matched_entry":"alpha beta"}]),
        );
        assert_eq!(
            plan_pending(&p, &["alpha beta".into()], 1).unwrap().entries,
            ["z"]
        )
    }
    #[test]
    fn chain() {
        let p = batch(
            json!([{"action":"patch","matched_entry":"alpha beta","old_text":"beta","content":"old"},{"action":"patch","matched_entry":"alpha old","old_text":"old","content":"new"}]),
        );
        assert_eq!(plan(p).unwrap().entries, ["alpha new"])
    }
    #[test]
    fn atomic() {
        let live = vec!["a".to_string()];
        let p = batch(
            json!([{"action":"remove","matched_entry":"a"},{"action":"remove","matched_entry":"a"}]),
        );
        assert!(plan_pending(&p, &live, 10).is_err());
        assert_eq!(live, ["a"])
    }
    #[test]
    fn clone() {
        let mut l = LiveEntries::default();
        let p = json!({"action":"remove","matched_entry":"one"});
        assert_eq!(
            l.preview(&p, |_| Ok(vec!["one".into()])).unwrap(),
            l.preview(&p, |_| panic!()).unwrap()
        )
    }
    #[test]
    fn cache_error() {
        let mut l = LiveEntries::default();
        assert_eq!(l.preview(&json!({}), |_| Err(503)), Err(503));
        assert_eq!(l.preview(&json!({}), |_| panic!()), Err(503))
    }
    #[test]
    fn invalid() {
        assert_eq!(
            LiveEntries::default().preview(&json!({"target":"bad"}), |_| panic!()),
            Err(400)
        )
    }
    #[test]
    fn legacy() {
        assert_eq!(as_text(&json!([null, 1, false, true])), "\n1\nFalse\nTrue")
    }
}
