#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/prompt_history.rs"]
pub mod support;
use fixture::json;
use support::*;

#[test]
fn missing() {
    let mut v = setup();
    assert_eq!(v.list(), json!([]));
    assert!(!v.file().exists());
}
#[test]
fn empty() {
    let mut v = setup();
    v.seed("");
    assert_eq!(v.list(), json!([]));
    assert!(v.add("first"));
    assert_eq!(v.list(), json!(["first"]));
}
#[test]
fn toolkit_format() {
    let mut v = setup();
    v.seed("\n# 2026-12-31 12:01:02.123456\n+one\n+two\n\n# later\n+three\n");
    assert_eq!(v.list(), json!(["three", "one\ntwo"]));
}
#[test]
fn without_header() {
    let mut v = setup();
    v.seed("+one\n+two");
    assert_eq!(v.list(), json!(["one\ntwo"]));
}
#[test]
fn crlf() {
    let mut v = setup();
    v.seed("# date\r\n+first\r\n+second\r\n");
    assert_eq!(v.list(), json!(["first\nsecond"]));
    let before = v.read();
    assert!(v.add("first\r\nsecond"));
    assert_eq!(v.read(), before);
}
#[test]
fn multiline_round_trip() {
    let mut v = setup();
    assert!(v.add("  a\n\n# header\n+prefix\n\tb  "));
    let raw = v.read();
    assert!(raw.starts_with("\n# "));
    assert!(raw.ends_with("\n+a\n+\n+# header\n++prefix\n+\tb\n"));
    assert_eq!(v.list(), json!(["a\n\n# header\n+prefix\n\tb"]));
}
#[test]
fn preserve_unicode() {
    let mut v = setup();
    let text = "入力 👩‍💻 e\u{301} 大阪";
    assert!(v.add(text));
    assert_eq!(v.list(), json!([text]));
}
#[test]
fn consecutive_repeat() {
    let mut v = setup();
    assert!(v.add("x"));
    let first = v.read();
    assert!(v.add(" x "));
    assert_eq!(v.read(), first);
    assert!(v.add("y"));
    assert!(v.add("x"));
    assert_eq!(v.read().matches("+x\n").count(), 2);
    assert_eq!(v.list(), json!(["x", "y"]));
}
#[test]
fn trim_before_unique() {
    let mut v = setup();
    v.seed("+hello\n\n+  hi \n\n+ hello \n\n+  \n");
    assert_eq!(v.list(), json!(["hello", "hi"]));
}
#[test]
fn skip_malformed() {
    let mut v = setup();
    v.seed(b"# old\n+old\n# empty\n# bad\n+part\n+\xff\n+fragment\n# last\n+ok");
    assert_eq!(v.list(), json!(["ok", "old"]));
}
#[test]
fn duplicate_after_corrupt() {
    let mut v = setup();
    v.seed(b"+old\n# next\n+\xff\n");
    assert!(v.add("old"));
    assert!(fs::read(v.file()).unwrap().ends_with(b"+old\n"));
    assert_eq!(v.list(), json!(["old"]));
}
#[test]
fn skip_long_lines() {
    let mut v = setup();
    v.seed(format!(
        "+old\n# body\n+begin\n+{}\n+tail\n# next\n+new\n",
        "x".repeat(96000)
    ));
    assert_eq!(v.list(), json!(["new", "old"]));
}
#[test]
fn oversized_many_lines() {
    let mut v = setup();
    v.seed(format!("+old\n# next\n{}+last\n", "+a\n".repeat(11000)));
    assert_eq!(v.list(), json!(["old"]));
}
#[test]
fn long_repeat() {
    let mut v = setup();
    let t = "話".repeat(24000);
    assert!(v.add(&t));
    let size = v.read().len();
    assert!(v.add(&t));
    assert_eq!(v.read().len(), size);
    assert_eq!(v.list(), json!([]));
}
#[test]
fn char_limit() {
    let mut v = setup();
    let text = "星".repeat(2000);
    assert!(v.add(&text));
    assert!(v.add(&(text.clone() + "x")));
    assert_eq!(v.list(), json!([text]));
}
#[test]
fn entry_limit() {
    let mut v = setup();
    let mut s = String::new();
    for i in 0..1010 {
        s.push_str(&format!("\n# date\n+item{i}\n"));
    }
    v.seed(s);
    let r = v.list();
    assert_eq!(r.as_array().unwrap().len(), 1000);
    assert_eq!(r[0], "item1009");
    assert_eq!(r[999], "item10");
}
#[test]
fn byte_boundary() {
    let mut v = setup();
    for shift in 0..5 {
        let gap = ".".repeat(65526 + shift);
        v.seed(format!("# first\n+前半\n+後半\n#{gap}\n+last\n"));
        assert_eq!(v.list(), json!(["last", "前半\n後半"]));
    }
}
#[test]
fn scan_limit() {
    let mut v = setup();
    v.seed(format!(
        "+too old\n# partial\n+{}\n+not a separate prompt\n# last\n+last\n",
        "a".repeat(16 * 1024 * 1024)
    ));
    assert_eq!(v.list(), json!(["last"]));
}
#[test]
fn concurrent_different() {
    let mut v = setup();
    let home = &v.owner.scope.home;
    std::thread::scope(|group| {
        for i in 0..16 {
            group.spawn(move || {
                let a = identity();
                legacy(&a, home)
                    .add_history(&json!({"text":format!("first{i}\nsecond{i}")}))
                    .unwrap();
            });
        }
    });
    let items = v.list();
    assert_eq!(items.as_array().unwrap().len(), 16);
    for i in 0..16 {
        assert!(items
            .as_array()
            .unwrap()
            .contains(&json!(format!("first{i}\nsecond{i}"))));
    }
}
#[test]
fn concurrent_repeat() {
    let v = setup();
    let home = &v.owner.scope.home;
    std::thread::scope(|group| {
        for _ in 0..12 {
            group.spawn(move || {
                let a = identity();
                legacy(&a, home)
                    .add_history(&json!({"text":"same"}))
                    .unwrap();
            });
        }
    });
    assert_eq!(v.read().matches("+same\n").count(), 1);
}
#[test]
fn legacy_round_trip() {
    let mut v = setup();
    let a = identity();
    legacy(&a, &v.owner.scope.home)
        .add_history(&json!({"profile":"work","text":"first"}))
        .unwrap();
    assert_eq!(v.list(), json!(["first"]));
    assert!(v.add("second"));
    assert_eq!(
        legacy(&a, &v.owner.scope.home)
            .list_history(&json!({}))
            .unwrap()["entries"],
        json!(["second", "first"])
    );
}
#[test]
fn legacy_denials() {
    let v = setup();
    let mut a = identity();
    let h = legacy(&a, &v.owner.scope.home);
    assert!(h.list_history(&json!({"text":"x"})).is_err());
    assert!(h.list_history(&json!({"profile":"other"})).is_err());
    a.capabilities.clear();
    assert!(legacy(&a, &v.owner.scope.home)
        .list_history(&json!({}))
        .is_err());
}
#[test]
fn legacy_extra_exclusions() {
    let v = setup();
    let a = identity();
    let h = legacy(&a, &v.owner.scope.home);
    for s in ["local-only", "password=synthetic-value"] {
        assert_eq!(
            h.add_history(&json!({"text":s})).unwrap()["remembered"],
            false
        );
    }
    assert!(!v.file().exists());
}
#[test]
fn directory() {
    let mut v = setup();
    fs::create_dir(v.file()).unwrap();
    for (m, p) in [(LIST, json!({})), (ADD, json!({"text":"x"}))] {
        assert_eq!(v.send(m, p)["error"]["code"], 5001);
    }
}
#[cfg(unix)]
#[test]
fn private_mode() {
    use std::os::unix::fs::PermissionsExt;
    let mut v = setup();
    assert!(v.add("x"));
    assert_eq!(
        fs::metadata(v.file()).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
#[cfg(unix)]
#[test]
fn repeat_tightens_mode() {
    use std::os::unix::fs::PermissionsExt;
    let mut v = setup();
    v.seed("+x\n");
    fs::set_permissions(v.file(), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(v.add("x"));
    assert_eq!(v.read(), "+x\n");
    assert_eq!(
        fs::metadata(v.file()).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
#[cfg(unix)]
#[test]
fn linked_file() {
    let mut v = setup();
    let target = v.app.dir.join("private");
    fs::write(&target, "+PRIVATE\n").unwrap();
    std::os::unix::fs::symlink(&target, v.file()).unwrap();
    assert!(v.send(LIST, json!({})).get("error").is_some());
    assert!(v.send(ADD, json!({"text":"x"})).get("error").is_some());
    assert_eq!(fs::read_to_string(target).unwrap(), "+PRIVATE\n");
}
#[cfg(unix)]
#[test]
fn hard_link() {
    let mut v = setup();
    v.seed("+PRIVATE");
    fs::hard_link(v.file(), v.app.dir.join("copy")).unwrap();
    assert!(v.send(LIST, json!({})).get("error").is_some());
    assert!(v.send(ADD, json!({"text":"x"})).get("error").is_some());
    assert_eq!(v.read(), "+PRIVATE");
}
#[cfg(unix)]
#[test]
fn linked_home() {
    let mut v = setup();
    let link = v.app.dir.join("alias");
    std::os::unix::fs::symlink(&v.owner.scope.home, &link).unwrap();
    v.owner.scope.home = link;
    assert_eq!(v.send(ADD, json!({"text":"x"}))["error"]["code"], 4001);
    assert!(!v.file().exists());
}
#[test]
fn headers() {
    for text in [
        "Authorization: Bearer synthetic-example",
        "X-API-Key: dummy-value",
        "Cookie: sample=dummy",
        "Bearer test000000000",
    ] {
        assert!(carries_credential(text), "{text}");
    }
}
#[test]
fn query_fields() {
    for field in [
        "refresh_token",
        "id_token",
        "JWT",
        "client_secret",
        "x-goog-signature",
        "access%5Ftoken",
        "sig",
    ] {
        let s = format!("https://example.invalid/a?view=ok&{field}=synthetic");
        assert!(carries_credential(&s), "{s}");
    }
}
#[test]
fn split_shapes() {
    for text in [
        "sk-abcdef\nghijklmnop",
        "sk-abcdef\u{200b}ghijklmnop",
        "password:\n demo-value",
        "Authorization:\tBearer synthetic-value",
    ] {
        assert!(carries_credential(text), "{text}");
    }
}
#[test]
fn armored_block() {
    assert!(carries_credential(
        "example\n-----BEGIN PRIVATE KEY-----\nexample\n-----END PRIVATE KEY-----"
    ));
}
#[test]
fn non_secrets() {
    for text in [
        "こんにちは",
        "call +1 555 123 4567",
        "https://example.invalid/search?q=weather",
        "git status",
        "🌸\n二行目",
    ] {
        assert!(!carries_credential(text), "{text}");
    }
}
