#[path = "web_skills/root.rs"]
mod root;
use amateras_agent::tools::skill_usage::{
    activity_count, load_usage, load_usage_strict, set_locked,
};
use root::Root;
use serde_json::json;
use std::fs;
const FILE: &str = ".usage.json";

mod counts {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(activity_count(&json!({})), 0)
    }
    #[test]
    fn use_event() {
        assert_eq!(activity_count(&json!({"use_count":4})), 4)
    }
    #[test]
    fn view() {
        assert_eq!(activity_count(&json!({"view_count":2})), 2)
    }
    #[test]
    fn patch() {
        assert_eq!(activity_count(&json!({"patch_count":5})), 5)
    }
    #[test]
    fn combined() {
        assert_eq!(
            activity_count(&json!({"use_count":1,"view_count":2,"patch_count":3})),
            6
        )
    }
    #[test]
    fn float() {
        assert_eq!(activity_count(&json!({"use_count":2.9})), 2)
    }
    #[test]
    fn strings() {
        assert_eq!(
            activity_count(&json!({"use_count":" 5 ","view_count":"3"})),
            8
        )
    }
    #[test]
    fn negative() {
        assert_eq!(activity_count(&json!({"patch_count":-2})), -2)
    }
    #[test]
    fn invalid() {
        assert_eq!(
            activity_count(&json!({"patch_count":"oops","view_count":[],"use_count":{}})),
            0
        )
    }
    #[test]
    fn bool_value() {
        assert_eq!(activity_count(&json!({"patch_count":true})), 1)
    }
    #[test]
    fn ignore_other() {
        assert_eq!(activity_count(&json!({"loaded":18,"locked":true})), 0)
    }
    #[test]
    fn null() {
        assert_eq!(activity_count(&json!(null)), 0)
    }
}

mod records {
    use super::*;
    #[test]
    fn missing() {
        let r = Root::new();
        assert_eq!(load_usage_strict(&r.0).unwrap(), json!({}))
    }
    #[test]
    fn new_lock() {
        let r = Root::new();
        set_locked(&r.0, "a", true).unwrap();
        assert_eq!(load_usage(&r.0), json!({"a":{"locked":true}}))
    }
    #[test]
    fn unlock() {
        let r = Root::new();
        set_locked(&r.0, "a", true).unwrap();
        set_locked(&r.0, "a", false).unwrap();
        assert_eq!(load_usage(&r.0)["a"]["locked"], false)
    }
    #[test]
    fn preserve() {
        let r = Root::new();
        r.write(
            FILE,
            json!({"a":{"view_count":4,"pinned":true},"b":{"locked":true}}).to_string(),
        );
        set_locked(&r.0, "a", true).unwrap();
        assert_eq!(
            load_usage(&r.0),
            json!({"a":{"view_count":4,"pinned":true,"locked":true},"b":{"locked":true}})
        )
    }
    #[test]
    fn bom() {
        let r = Root::new();
        r.write(FILE, "\u{feff}{\"a\":{}}");
        assert_eq!(load_usage_strict(&r.0).unwrap(), json!({"a":{}}))
    }
    #[test]
    fn filter() {
        let r = Root::new();
        r.write(FILE, json!({"a":4,"b":false,"c":{}}).to_string());
        assert_eq!(load_usage(&r.0), json!({"c":{}}))
    }
    #[test]
    fn wide() {
        let r = Root::new();
        r.write(FILE, " ".repeat(2 * 1024 * 1024 + 1));
        assert!(set_locked(&r.0, "a", true).is_err())
    }
    #[test]
    fn directory() {
        let r = Root::new();
        fs::create_dir(r.0.join(FILE)).unwrap();
        assert!(set_locked(&r.0, "a", true).is_err())
    }
    #[test]
    fn hardlink() {
        let r = Root::new();
        r.write("copy", "{}");
        fs::hard_link(r.0.join("copy"), r.0.join(FILE)).unwrap();
        assert!(set_locked(&r.0, "a", true).is_err())
    }
    #[test]
    fn concurrent() {
        let r = Root::new();
        std::thread::scope(|scope| {
            for i in 0..12 {
                let root = &r.0;
                scope.spawn(move || set_locked(root, &format!("skill-{i}"), true).unwrap());
            }
        });
        assert_eq!(load_usage(&r.0).as_object().unwrap().len(), 12)
    }
    #[test]
    fn empty() {
        let r = Root::new();
        let original = "";
        r.write(FILE, original);
        assert!(load_usage_strict(&r.0).is_err());
        assert_eq!(load_usage(&r.0), json!({}));
        assert!(set_locked(&r.0, "a", true).is_err());
        assert_eq!(fs::read_to_string(r.0.join(FILE)).unwrap(), original)
    }
    #[test]
    fn array() {
        let r = Root::new();
        let original = "[]";
        r.write(FILE, original);
        assert!(load_usage_strict(&r.0).is_err());
        assert_eq!(load_usage(&r.0), json!({}));
        assert!(set_locked(&r.0, "a", true).is_err());
        assert_eq!(fs::read_to_string(r.0.join(FILE)).unwrap(), original)
    }
    #[test]
    fn boolean() {
        let r = Root::new();
        let original = "false";
        r.write(FILE, original);
        assert!(load_usage_strict(&r.0).is_err());
        assert_eq!(load_usage(&r.0), json!({}));
        assert!(set_locked(&r.0, "a", true).is_err());
        assert_eq!(fs::read_to_string(r.0.join(FILE)).unwrap(), original)
    }
    #[test]
    fn number() {
        let r = Root::new();
        let original = "1";
        r.write(FILE, original);
        assert!(load_usage_strict(&r.0).is_err());
        assert_eq!(load_usage(&r.0), json!({}));
        assert!(set_locked(&r.0, "a", true).is_err());
        assert_eq!(fs::read_to_string(r.0.join(FILE)).unwrap(), original)
    }
    #[test]
    fn invalid() {
        let r = Root::new();
        let original = "{";
        r.write(FILE, original);
        assert!(load_usage_strict(&r.0).is_err());
        assert_eq!(load_usage(&r.0), json!({}));
        assert!(set_locked(&r.0, "a", true).is_err());
        assert_eq!(fs::read_to_string(r.0.join(FILE)).unwrap(), original)
    }
    #[test]
    fn null() {
        let r = Root::new();
        let original = "null";
        r.write(FILE, original);
        assert!(load_usage_strict(&r.0).is_err());
        assert_eq!(load_usage(&r.0), json!({}));
        assert!(set_locked(&r.0, "a", true).is_err());
        assert_eq!(fs::read_to_string(r.0.join(FILE)).unwrap(), original)
    }
    #[test]
    fn text() {
        let r = Root::new();
        let original = "\"data\"";
        r.write(FILE, original);
        assert!(load_usage_strict(&r.0).is_err());
        assert_eq!(load_usage(&r.0), json!({}));
        assert!(set_locked(&r.0, "a", true).is_err());
        assert_eq!(fs::read_to_string(r.0.join(FILE)).unwrap(), original)
    }
    #[test]
    fn no_name() {
        let r = Root::new();
        assert!(set_locked(&r.0, "", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
    #[test]
    fn dot() {
        let r = Root::new();
        assert!(set_locked(&r.0, ".", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
    #[test]
    fn hidden() {
        let r = Root::new();
        assert!(set_locked(&r.0, ".private", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
    #[test]
    fn nested() {
        let r = Root::new();
        assert!(set_locked(&r.0, "a/b", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
    #[test]
    fn escape() {
        let r = Root::new();
        assert!(set_locked(&r.0, "../file", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
    #[test]
    fn colon() {
        let r = Root::new();
        assert!(set_locked(&r.0, "x:y", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
    #[test]
    fn space() {
        let r = Root::new();
        assert!(set_locked(&r.0, " a", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
    #[test]
    fn backslash() {
        let r = Root::new();
        assert!(set_locked(&r.0, "a\\b", true).is_err());
        assert!(!r.0.join(FILE).exists())
    }
}

#[cfg(unix)]
#[test]
fn symlink() {
    let r = Root::new();
    r.write("other", "{}");
    std::os::unix::fs::symlink(r.0.join("other"), r.0.join(FILE)).unwrap();
    assert!(set_locked(&r.0, "a", true).is_err());
    assert_eq!(fs::read_to_string(r.0.join("other")).unwrap(), "{}")
}
#[cfg(unix)]
#[test]
fn permissions() {
    use std::os::unix::fs::PermissionsExt;
    let r = Root::new();
    set_locked(&r.0, "a", true).unwrap();
    assert_eq!(
        fs::metadata(r.0.join(FILE)).unwrap().permissions().mode() & 0o777,
        0o600
    )
}
