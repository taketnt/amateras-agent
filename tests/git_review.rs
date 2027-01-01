use amateras_agent::hermes_cli::web_git::{Changes, Comparison, Review, Side};
use serde_json::{json, Value};
use std::collections::BTreeMap;
fn sample() -> Review {
    let mut r = Review::default();
    r.set_recent("first\nsecond");
    for (side, text) in [
        (Side::Index, "index"),
        (Side::Head, "head"),
        (Side::Working, "work"),
    ] {
        r.patch(side, "lib.rs", text.into());
    }
    r.patch(Side::New, "fresh", "new".into());
    let mut branch = Comparison::new("4\t3\tlib.rs\n-\t-\tasset\n");
    branch.patch("lib.rs", "base change".into());
    r.set_branch("abc", branch);
    let mut turn = Comparison::new("0\t2\tremoved\n1\t5\told => renamed");
    turn.patch("removed", "turn change".into());
    r.set_turn("turn", turn);
    r
}
fn state(staged: bool) -> Changes {
    let xy = if staged { "MM" } else { ".M" };
    Changes::parse(
        &format!("1 {xy} N... a b c d e lib.rs\0? fresh\0"),
        "3\t1\tlib.rs",
        "1\t0\tlib.rs",
        "2\t1\tlib.rs",
        &BTreeMap::from([("fresh".into(), 5)]),
        None,
    )
}
fn allow(_: &str) -> bool {
    true
}
mod revisions {
    use super::*;
    #[test]
    fn default_head() {
        let mut r = Review::default();
        let id = "a".repeat(40);
        assert!(r.set_revision("HEAD", &id));
        assert_eq!(r.revision(""), Ok(Some(id.as_str())))
    }
    #[test]
    fn other_ref() {
        let mut r = Review::default();
        let id = "B".repeat(64);
        assert!(r.set_revision("refs/heads/dev", &id));
        assert_eq!(r.revision("refs/heads/dev"), Ok(Some(id.as_str())))
    }
    #[test]
    fn invalid_sha() {
        let mut r = Review::default();
        for sha in ["a".repeat(39), "a".repeat(41), "g".repeat(40), "".into()] {
            assert!(!r.set_revision("HEAD", &sha));
        }
        assert_eq!(r.revision("HEAD"), Ok(None))
    }
    #[test]
    fn replaces() {
        let mut r = Review::default();
        r.set_revision("HEAD", &"a".repeat(40));
        let id = "b".repeat(40);
        r.set_revision("HEAD", &id);
        assert_eq!(r.revision("HEAD"), Ok(Some(id.as_str())))
    }
    #[test]
    fn bad_name() {
        let mut r = Review::default();
        for name in [
            "-n",
            "--all",
            "a b",
            "a\nb",
            "\0",
            " a",
            "a\tb",
            &"x".repeat(1025),
        ] {
            assert!(!r.set_revision(name, &"a".repeat(40)));
            assert_eq!(r.revision(name), Err(400));
            assert!(!r.set_branch(name, Comparison::default()));
            assert!(!r.set_turn(name, Comparison::default()))
        }
    }
    #[test]
    fn unknown() {
        assert_eq!(sample().revision("main"), Ok(None))
    }
    #[test]
    fn tag() {
        let mut r = Review::default();
        assert!(r.set_revision("v2^{}", &"a".repeat(40)))
    }
    #[test]
    fn literal() {
        let mut r = Review::default();
        r.set_revision("HEAD", &"a".repeat(40));
        assert_eq!(r.revision("HEAD~1"), Ok(None))
    }
}
mod selection {
    use super::*;
    #[test]
    fn head() {
        assert_eq!(sample().diff(Side::Head, "lib.rs"), "head")
    }
    #[test]
    fn index() {
        assert_eq!(sample().diff(Side::Index, "lib.rs"), "index")
    }
    #[test]
    fn working() {
        assert_eq!(sample().diff(Side::Working, "lib.rs"), "work")
    }
    #[test]
    fn fallback() {
        assert_eq!(sample().diff(Side::Head, "fresh"), "new");
        assert_eq!(sample().diff(Side::Working, "fresh"), "new")
    }
    #[test]
    fn not_staged() {
        assert_eq!(sample().diff(Side::Index, "fresh"), "")
    }
    #[test]
    fn clean() {
        assert_eq!(sample().diff(Side::Head, "unlisted"), "")
    }
    #[test]
    fn white() {
        let mut r = sample();
        r.patch(Side::Working, "fresh", " \n".into());
        assert_eq!(r.diff(Side::Working, "fresh"), "new")
    }
    #[test]
    fn tracked_first() {
        let mut r = sample();
        r.patch(Side::Head, "fresh", "tracked".into());
        assert_eq!(r.diff(Side::Head, "fresh"), "tracked")
    }
    #[test]
    fn branch() {
        assert_eq!(
            sample().comparison_diff("branch", "other", "lib.rs"),
            Ok("base change")
        )
    }
    #[test]
    fn turn() {
        assert_eq!(
            sample().comparison_diff("lastTurn", "turn", "removed"),
            Ok("turn change")
        )
    }
    #[test]
    fn unrelated_turn() {
        assert_eq!(
            sample().comparison_diff("lastTurn", "missing", "removed"),
            Ok("")
        )
    }
    #[test]
    fn no_base() {
        assert_eq!(sample().comparison_diff("lastTurn", "", "removed"), Ok(""))
    }
    #[test]
    fn invalid() {
        assert_eq!(
            sample().comparison_diff("lastTurn", "--all", "removed"),
            Err(400)
        )
    }
    #[test]
    fn no_leak() {
        assert_eq!(sample().comparison_diff("branch", "", "fresh"), Ok(""))
    }
    #[test]
    fn require_stats() {
        let mut r = sample();
        let mut c = Comparison::default();
        c.patch("path", "oops".into());
        r.set_branch("x", c);
        assert_eq!(r.comparison_diff("branch", "", "path"), Ok(""))
    }
    #[test]
    fn replace() {
        let mut r = sample();
        r.set_branch("next", Comparison::default());
        assert_eq!(r.comparison_diff("branch", "", "lib.rs"), Ok(""))
    }
    #[test]
    fn exact() {
        let mut r = sample();
        r.patch(Side::Index, "a[0]", "square".into());
        assert_eq!(r.diff(Side::Index, "a0"), "");
        assert_eq!(r.diff(Side::Index, "a[0]"), "square")
    }
}
mod lists {
    use super::*;
    fn list(scope: &str, base: &str) -> Value {
        sample()
            .list(scope, base, Some(&state(true)), allow)
            .unwrap()
    }
    #[test]
    fn current() {
        assert_eq!(list("uncommitted", ""), state(true).review)
    }
    #[test]
    fn branch() {
        assert_eq!(
            list("branch", ""),
            json!({"base":"abc","files":[{"path":"asset","added":0,"removed":0,"staged":false,"status":"M"},{"path":"lib.rs","added":4,"removed":3,"staged":false,"status":"M"}]})
        )
    }
    #[test]
    fn branch_ignores_query_base() {
        assert_eq!(list("branch", "user"), list("branch", ""))
    }
    #[test]
    fn turn() {
        let v = list("lastTurn", "turn");
        assert_eq!(v["base"], "turn");
        assert_eq!(v["files"].as_array().unwrap().len(), 3);
        assert_eq!(
            v["files"][0],
            json!({"path":"fresh","added":5,"removed":0,"status":"?","staged":false})
        );
        assert_eq!(v["files"][1]["path"], "removed");
        assert_eq!(v["files"][2]["path"], "renamed")
    }
    #[test]
    fn missing_turn() {
        assert_eq!(list("lastTurn", "other"), json!({"base":null,"files":[]}))
    }
    #[test]
    fn no_base() {
        assert_eq!(list("lastTurn", ""), json!({"base":null,"files":[]}))
    }
    #[test]
    fn missing_branch() {
        assert_eq!(
            Review::default()
                .list("branch", "", Some(&state(false)), allow)
                .unwrap(),
            json!({"base":null,"files":[]})
        )
    }
    #[test]
    fn no_state() {
        assert_eq!(
            sample().list("uncommitted", "", None, allow).unwrap(),
            json!({"base":null,"files":[]})
        )
    }
    #[test]
    fn denied() {
        for scope in ["branch", "lastTurn", "uncommitted"] {
            let result = sample()
                .list(scope, "turn", Some(&state(true)), |_| false)
                .unwrap();
            assert_eq!(result["files"], json!([]))
        }
    }
    #[test]
    fn some() {
        let r = sample()
            .list("lastTurn", "turn", Some(&state(true)), |name| {
                name == "removed"
            })
            .unwrap();
        assert_eq!(r["files"].as_array().unwrap().len(), 1)
    }
    #[test]
    fn duplicate() {
        let mut r = sample();
        r.set_turn("turn", Comparison::new("7\t1\tfresh"));
        let v = r
            .list("lastTurn", "turn", Some(&state(false)), allow)
            .unwrap();
        assert_eq!(
            v["files"],
            json!([{"path":"fresh","added":7,"removed":1,"status":"M","staged":false}])
        )
    }
    #[test]
    fn bad_scope() {
        assert_eq!(sample().list("bogus", "", None, allow), Err(400))
    }
}
mod context {
    use super::*;
    #[test]
    fn staged() {
        assert_eq!(
            sample().context(Some(&state(true)), allow),
            json!({"diff":"index\n# New (untracked) files:\n#   fresh\n","recent":"first\nsecond"})
        )
    }
    #[test]
    fn head() {
        assert_eq!(
            sample().context(Some(&state(false)), allow)["diff"],
            "head\n# New (untracked) files:\n#   fresh\n"
        )
    }
    #[test]
    fn missing() {
        assert_eq!(
            sample().context(None, allow),
            json!({"diff":"","recent":""})
        )
    }
    #[test]
    fn filter() {
        assert_eq!(
            sample().context(Some(&state(true)), |p| p == "lib.rs")["diff"],
            "index"
        )
    }
    #[test]
    fn denied() {
        assert_eq!(sample().context(Some(&state(true)), |_| false)["diff"], "")
    }
    #[test]
    fn no_fallback() {
        let mut r = Review::default();
        r.patch(Side::Head, "lib.rs", "secret".into());
        assert_eq!(r.context(Some(&state(true)), |p| p == "lib.rs")["diff"], "")
    }
    #[test]
    fn sorted() {
        let mut r = sample();
        r.patch(Side::Index, "a", "first\n".into());
        r.patch(Side::Index, "z", "\nlast".into());
        assert_eq!(
            r.context(Some(&state(true)), |p| p != "fresh")["diff"],
            "first\nindex\nlast"
        )
    }
    #[test]
    fn recent_limit() {
        let mut r = sample();
        r.set_recent("1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11");
        assert_eq!(
            r.context(Some(&state(false)), allow)["recent"],
            "1\n2\n3\n4\n5\n6\n7\n8\n9\n10"
        )
    }
    #[test]
    fn recent_trim() {
        let mut r = sample();
        r.set_recent(" one\r\ntwo  ");
        assert_eq!(r.context(Some(&state(true)), allow)["recent"], "one\ntwo")
    }
    #[test]
    fn exact_max() {
        let mut r = Review::default();
        let text = "文".repeat(120000);
        r.patch(Side::Head, "a", text.clone());
        assert_eq!(r.context(Some(&state(false)), |p| p == "a")["diff"], text)
    }
    #[test]
    fn truncate_unicode() {
        let mut r = Review::default();
        let text = "🦀".repeat(119999);
        r.patch(Side::Head, "a", text.clone());
        r.patch(Side::Head, "b", "文abc".into());
        r.patch(Side::Head, "c", "d".into());
        assert_eq!(
            r.context(Some(&state(false)), |p| p != "fresh")["diff"],
            format!("{text}文\n# diff truncated: 4 chars omitted\n")
        )
    }
    #[test]
    fn omitted() {
        let raw = (0..82)
            .map(|i| format!("? new{i:02}\0"))
            .collect::<Vec<_>>()
            .concat();
        let changes = Changes::parse(&raw, "", "", "", &BTreeMap::new(), None);
        let r = Review::default().context(Some(&changes), allow);
        let value = r["diff"].as_str().unwrap();
        assert_eq!(value.matches("#   new").count(), 80);
        assert!(value.ends_with("#   ... 2 more omitted\n"))
    }
}
