use amateras_agent::hermes_cli::web_git::{resolve_rename_path, untracked_lines, Changes};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn changes(raw: &str) -> Changes {
    Changes::parse(raw, "", "", "", &BTreeMap::new(), Some("main"))
}
fn status(raw: &str) -> Value {
    changes(raw).status
}
fn tracked(xy: &str, name: &str) -> String {
    format!("1 {xy} N... 100644 100644 100644 abc def {name}\0")
}
mod headers {
    use super::*;
    #[test]
    fn head() {
        let r = status("# branch.oid a123\0# branch.head feat/nested\0");
        assert_eq!(r["branch"], "feat/nested");
        assert_eq!(r["detached"], false);
        assert_eq!(r["defaultBranch"], "main")
    }
    #[test]
    fn detached() {
        let r = status("# branch.head (detached)\0");
        assert_eq!(r["branch"], Value::Null);
        assert_eq!(r["detached"], true)
    }
    #[test]
    fn divergence() {
        let r = status("# branch.ab +21 -17\0");
        assert_eq!(r["ahead"], 21);
        assert_eq!(r["behind"], 17)
    }
    #[test]
    fn unusual_order() {
        let r = status("# branch.ab -3 +2\0");
        assert_eq!(r["ahead"], 2);
        assert_eq!(r["behind"], 3)
    }
    #[test]
    fn malformed() {
        let r = status("# branch.ab + -x\0");
        assert_eq!(r["ahead"], 0);
        assert_eq!(r["behind"], 0)
    }
    #[test]
    fn clean() {
        let r = status("");
        for k in [
            "ahead",
            "behind",
            "changed",
            "staged",
            "unstaged",
            "untracked",
            "conflicted",
            "added",
            "removed",
        ] {
            assert_eq!(r[k], 0)
        }
        assert_eq!(r["files"], json!([]))
    }
    #[test]
    fn ignored() {
        assert_eq!(
            status("! ignored\0# branch.upstream origin/main\0")["changed"],
            0
        )
    }
}
mod porcelain {
    use super::*;
    #[test]
    fn index() {
        let r = status(&tracked("A.", "new file"));
        assert_eq!(
            r["files"][0],
            json!({"path":"new file","staged":true,"unstaged":false,"untracked":false,"conflicted":false})
        )
    }
    #[test]
    fn unstaged() {
        let c = changes(&tracked(".D", "deleted"));
        assert_eq!(c.status["unstaged"], 1);
        assert_eq!(c.status["staged"], 0);
        assert_eq!(c.review["files"][0]["status"], "D")
    }
    #[test]
    fn both() {
        let c = changes(&tracked("AM", "app"));
        assert_eq!(c.status["changed"], 1);
        assert_eq!(c.status["staged"], 1);
        assert_eq!(c.status["unstaged"], 1);
        assert_eq!(c.review["files"][0]["status"], "A")
    }
    #[test]
    fn untracked() {
        let r = status("? new path\0");
        assert_eq!(
            r["files"][0],
            json!({"path":"new path","staged":false,"unstaged":true,"untracked":true,"conflicted":false})
        )
    }
    #[test]
    fn conflict() {
        let c = changes("u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict path\0");
        assert_eq!(c.status["files"][0]["path"], "conflict path");
        assert_eq!(c.status["conflicted"], 1);
        assert_eq!(c.status["unstaged"], 0);
        assert_eq!(c.status["staged"], 0);
        assert_eq!(c.review["files"][0]["status"], "U")
    }
    #[test]
    fn rename() {
        let c = changes("2 R. N... 100644 100644 100644 a b R100 new path\0? old\0? actual\0");
        assert_eq!(c.status["changed"], 2);
        assert_eq!(c.status["untracked"], 1);
        assert_eq!(c.status["files"][0]["path"], "new path");
        assert_eq!(c.review["files"][1]["status"], "R")
    }
    #[test]
    fn copy() {
        let c = changes("2 C. N... 100644 100644 100644 a b C100 copy\0# branch.head fake\0");
        assert_eq!(c.status["branch"], Value::Null);
        assert_eq!(c.review["files"][0]["status"], "C")
    }
    #[test]
    fn spaces() {
        let c = changes(&tracked(".M", " leading and trailing "));
        assert_eq!(c.review["files"][0]["path"], " leading and trailing ")
    }
    #[test]
    fn unicode_and_newline() {
        let name = "改行\nファイル\t名";
        assert_eq!(status(&tracked(".M", name))["files"][0]["path"], name)
    }
    #[test]
    fn literal_arrow() {
        assert_eq!(
            status(&tracked(".M", "literal => name"))["files"][0]["path"],
            "literal => name"
        )
    }
    #[test]
    fn partial() {
        assert_eq!(
            status("1 .M N...\x002 R. missing\0old\0u bad\0? \0\0x other\0")["changed"],
            0
        )
    }
    #[test]
    fn bad_xy() {
        let raw = tracked("é", "bad") + &tracked("M", "bad") + &tracked("MMM", "bad");
        assert_eq!(status(&raw)["changed"], 0)
    }
    #[test]
    fn sorted_review() {
        let c = changes("? z\0? a\0");
        assert_eq!(c.status["files"][0]["path"], "z");
        assert_eq!(c.review["files"][0]["path"], "a")
    }
    #[test]
    fn capped() {
        use std::fmt::Write;
        let mut raw = String::new();
        for i in 0..502 {
            write!(raw, "? file{i}\0").unwrap();
        }
        let counts = (0..502).map(|i| (format!("file{i}"), 2)).collect();
        let c = Changes::parse(&raw, "", "", "", &counts, None);
        assert_eq!(c.status["files"].as_array().unwrap().len(), 200);
        assert_eq!(c.status["changed"], 502);
        assert_eq!(c.status["unstaged"], 502);
        assert_eq!(c.status["untracked"], 502);
        assert_eq!(c.status["added"], 1000);
        assert_eq!(c.review["files"].as_array().unwrap().len(), 502)
    }
}
mod counts {
    use super::*;
    #[test]
    fn rename() {
        assert_eq!(resolve_rename_path("old => new"), "new")
    }
    #[test]
    fn nested_rename() {
        assert_eq!(
            resolve_rename_path("dir/{a => b}/src/lib.rs"),
            "dir/b/src/lib.rs"
        )
    }
    #[test]
    fn moved_up() {
        assert_eq!(resolve_rename_path("dir/{nested => }/file"), "dir/file")
    }
    #[test]
    fn spaces() {
        assert_eq!(resolve_rename_path("new file"), "new file")
    }
    #[test]
    fn stats() {
        let c = Changes::parse(
            &tracked("MM", "file"),
            "2\t3\tfile\n4\t1\tsrc\n",
            "3\t1\tfile",
            "2\t6\tfile",
            &BTreeMap::new(),
            None,
        );
        assert_eq!(c.status["added"], 6);
        assert_eq!(c.status["removed"], 4);
        assert_eq!(
            c.review,
            json!({"files":[{"added":5,"removed":7,"path":"file","status":"M","staged":true}],"base":null})
        )
    }
    #[test]
    fn binary() {
        let c = Changes::parse(
            &tracked(".M", "image"),
            "-\t-\timage",
            "",
            "-\t-\timage",
            &BTreeMap::new(),
            None,
        );
        assert_eq!(c.status["added"], 0);
        assert_eq!(c.review["files"][0]["removed"], 0)
    }
    #[test]
    fn rename_lookup() {
        let c = Changes::parse(
            "2 R. N... 100644 100644 100644 a b R090 dir/to/f\0dir/from/f\0",
            "",
            "5\t6\tdir/{from => to}/f",
            "",
            &BTreeMap::new(),
            None,
        );
        assert_eq!(c.review["files"][0]["added"], 5);
        assert_eq!(c.review["files"][0]["removed"], 6)
    }
    #[test]
    fn untracked() {
        let c = Changes::parse(
            "? new\0",
            "3\t2\told",
            "",
            "",
            &BTreeMap::from([("new".into(), 4)]),
            None,
        );
        assert_eq!(c.status["added"], 7);
        assert_eq!(c.review["files"][0]["added"], 4)
    }
    #[test]
    fn empty() {
        assert_eq!(untracked_lines(b""), 0)
    }
    #[test]
    fn terminated() {
        assert_eq!(untracked_lines(b"a\nb\n"), 2)
    }
    #[test]
    fn unterminated() {
        assert_eq!(untracked_lines(b"a\n\nb"), 3)
    }
    #[test]
    fn binary_file() {
        assert_eq!(untracked_lines(b"a\n\0b"), 0)
    }
    #[test]
    fn max() {
        assert_eq!(untracked_lines(&vec![1; 1024 * 1024]), 1)
    }
    #[test]
    fn oversized() {
        assert_eq!(untracked_lines(&vec![1; 1024 * 1024 + 1]), 0)
    }
}
