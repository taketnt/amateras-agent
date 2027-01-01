#[path = "web_skills/support.rs"]
mod support;
use amateras_agent::hermes_cli::web_routers::skills::SkillEditor;
use serde_json::{json, Value};
use std::fs;
use support::{get, put, request, Library};
fn editor(l: &Library) -> SkillEditor<'_> {
    SkillEditor {
        library: l.host(),
        description_limit: 200,
    }
}
fn body(name: &str, desc: &str) -> String {
    format!("---\nname: {name}\ndescription: {desc}\n---\nNew instructions")
}
fn payload() -> Value {
    json!({"name":"demo","content":body("demo","Read this.")})
}
fn create(h: &SkillEditor<'_>, v: Value) -> Result<Value, u16> {
    request(h, "POST", "", None, v)
}
fn save(h: &SkillEditor<'_>, v: Value) -> Result<Value, u16> {
    put(h, "/content", v)
}

mod creation {
    use super::*;
    #[test]
    fn simple() {
        let l = Library::new();
        let h = editor(&l);
        assert_eq!(create(&h, payload()).unwrap()["success"], true)
    }
    #[test]
    fn file() {
        let l = Library::new();
        let h = editor(&l);
        let result = create(&h, payload()).unwrap();
        assert_eq!(result["skill_md"], json!(l.dir().join("demo/SKILL.md")));
        assert_eq!(
            fs::read_to_string(l.dir().join("demo/SKILL.md")).unwrap(),
            body("demo", "Read this.")
        )
    }
    #[test]
    fn relative() {
        let l = Library::new();
        let h = editor(&l);
        assert_eq!(create(&h, payload()).unwrap()["path"], "demo")
    }
    #[test]
    fn category() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = " dev ".into();
        let j = create(&h, v).unwrap();
        assert_eq!(j["path"], "dev/demo");
        assert_eq!(j["category"], "dev")
    }
    #[test]
    fn blank() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = " ".into();
        assert!(create(&h, v).unwrap().get("category").is_none())
    }
    #[test]
    fn visible() {
        let l = Library::new();
        let h = editor(&l);
        create(&h, payload()).unwrap();
        assert_eq!(get(&h, "").unwrap()[0]["name"], "demo")
    }
    #[test]
    fn preview() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["content"] = body("demo", &"日".repeat(170)).into();
        assert_eq!(
            create(&h, v).unwrap()["_change"]["description"],
            "日".repeat(120)
        )
    }
    #[test]
    fn lint() {
        let l = Library::new();
        let h = editor(&l);
        assert_eq!(
            create(&h, payload()).unwrap()["lint_warnings"],
            json!(["missing-metadata"])
        )
    }
    #[test]
    fn refresh() {
        let l = Library::new();
        let h = editor(&l);
        create(&h, payload()).unwrap();
        assert_eq!(l.changes.get(), 1)
    }
    #[test]
    fn retry() {
        let l = Library::new();
        let h = editor(&l);
        create(&h, payload()).unwrap();
        assert_eq!(create(&h, payload()), Err(400));
        assert_eq!(l.changes.get(), 1)
    }
    #[test]
    fn empty_dir() {
        let l = Library::new();
        let h = editor(&l);
        fs::create_dir(l.dir().join("demo")).unwrap();
        assert!(create(&h, payload()).is_ok())
    }
    #[test]
    fn nonempty() {
        let l = Library::new();
        let h = editor(&l);
        l.root.write("skills/demo/existing", "keep");
        assert_eq!(create(&h, payload()), Err(400));
        assert_eq!(
            fs::read_to_string(l.dir().join("demo/existing")).unwrap(),
            "keep"
        )
    }
    #[test]
    fn file_conflict() {
        let l = Library::new();
        let h = editor(&l);
        l.root.write("skills/demo", "keep");
        assert_eq!(create(&h, payload()), Err(400))
    }
    #[test]
    fn category_conflict() {
        let l = Library::new();
        let h = editor(&l);
        l.add("dev", "dev");
        let mut v = payload();
        v["category"] = "dev".into();
        assert_eq!(create(&h, v), Err(409))
    }
    #[test]
    fn other_root() {
        let l = Library::new();
        let h = editor(&l);
        let mut h = h;
        let target = l.root.0.join("other");
        h.library.profiles.get_mut("default").unwrap().roots.create = Some(target.clone());
        let j = create(&h, payload()).unwrap();
        assert_eq!(j["path"], json!(target.join("demo")));
        assert!(!l.dir().join("demo").exists())
    }
    #[test]
    fn readonly() {
        let l = Library::new();
        let h = editor(&l);
        let mut h = h;
        h.library.writable = false;
        assert_eq!(create(&h, payload()), Err(403))
    }
    #[test]
    fn missing_content() {
        let l = Library::new();
        let h = editor(&l);
        assert_eq!(create(&h, json!({"name":"demo"})), Err(422))
    }
    #[test]
    fn missing_name() {
        let l = Library::new();
        let h = editor(&l);
        assert_eq!(create(&h, json!({"content":"x"})), Err(422))
    }
    #[test]
    fn missing_edit() {
        let l = Library::new();
        let h = editor(&l);
        assert_eq!(save(&h, payload()), Err(404))
    }
    #[test]
    fn blocked() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["content"] = (body("demo", "test") + "\u{200b}").into();
        assert_eq!(create(&h, v), Err(400));
        assert!(!l.dir().join("demo").exists());
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn revoked() {
        let l = Library::new();
        let h = editor(&l);
        let mut h = h;
        h.library
            .profiles
            .get_mut("default")
            .unwrap()
            .revoked
            .insert("demo".into(), "blocked".into());
        assert_eq!(create(&h, payload()), Err(409))
    }
    #[test]
    fn category_nested() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = "a/b".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn category_invalid() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = "..".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn category_reserved() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = "references".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn category_excluded() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = "node_modules".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn category_dot() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = ".hidden".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn category_uppercase() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = "ABC".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn category_backslash() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = "a\\b".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn category_long() {
        let l = Library::new();
        let h = editor(&l);
        let mut v = payload();
        v["category"] = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into();
        assert_eq!(create(&h, v), Err(400));
        assert_eq!(l.changes.get(), 0)
    }
}

mod editing {
    use super::*;
    #[test]
    fn replace() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        save(&h, payload()).unwrap();
        assert_eq!(
            get(&h, "/content?name=demo").unwrap()["content"],
            body("demo", "Read this.")
        )
    }
    #[test]
    fn path() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        assert_eq!(
            save(&h, payload()).unwrap()["path"],
            json!(l.dir().join("demo"))
        )
    }
    #[test]
    fn invalidation() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        save(&h, payload()).unwrap();
        assert_eq!(l.changes.get(), 1)
    }
    #[test]
    fn support_files() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        l.root.write("skills/demo/assets/a", "keep");
        save(&h, payload()).unwrap();
        assert_eq!(
            fs::read_to_string(l.dir().join("demo/assets/a")).unwrap(),
            "keep"
        )
    }
    #[test]
    fn user_lock() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        put(&h, "/lock", json!({"name":"demo","locked":true})).unwrap();
        save(&h, payload()).unwrap();
        assert_eq!(get(&h, "").unwrap()[0]["locked"], true)
    }
    #[test]
    fn disabled() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        put(&h, "/toggle", json!({"name":"demo","enabled":false})).unwrap();
        save(&h, payload()).unwrap();
        assert_eq!(get(&h, "").unwrap()[0]["enabled"], false)
    }
    #[test]
    fn renamed() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let mut v = payload();
        v["content"] = body("later", "Details").into();
        save(&h, v).unwrap();
        assert_eq!(get(&h, "").unwrap()[0]["name"], "later")
    }
    #[test]
    fn rename_conflict() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        l.add("other", "other");
        let mut v = payload();
        v["content"] = body("other", "Details").into();
        assert_eq!(save(&h, v), Err(400))
    }
    #[test]
    fn blocked() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let before = get(&h, "/content?name=demo").unwrap();
        let mut v = payload();
        v["content"] = (body("demo", "test") + "\u{200b}").into();
        assert_eq!(save(&h, v), Err(400));
        assert_eq!(get(&h, "/content?name=demo").unwrap(), before);
        assert_eq!(l.changes.get(), 0)
    }
    #[test]
    fn limit() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let mut h = h;
        h.description_limit = 4;
        assert_eq!(save(&h, payload()), Err(400))
    }
    #[test]
    fn unchanged() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let mut h = h;
        h.description_limit = 4;
        let mut v = payload();
        v["content"] = body("demo", "Example demo").into();
        assert!(save(&h, v).unwrap()["system_prompt_preview"].is_string())
    }
    #[test]
    fn malformed() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let mut v = payload();
        v["content"] = "plain".into();
        assert_eq!(save(&h, v), Err(400))
    }
    #[test]
    fn unknown_path() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let mut v = payload();
        v["path"] = json!(l.root.0);
        assert_eq!(save(&h, v), Err(404))
    }
    #[test]
    fn marker() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        l.root.write("skills/demo/.amateras-catalog.json", "{}");
        assert_eq!(save(&h, payload()), Err(409))
    }
    #[test]
    fn read_only() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let mut h = h;
        h.library.writable = false;
        assert_eq!(save(&h, payload()), Err(403))
    }
    #[test]
    fn external() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        l.root.write("ext/other/SKILL.md", "text");
        let mut h = h;
        h.library
            .profiles
            .get_mut("default")
            .unwrap()
            .roots
            .external
            .push(l.root.0.join("ext"));
        assert_eq!(
            save(&h, json!({"name":"other","content":body("other","hello")})),
            Err(403)
        )
    }
    #[test]
    fn foreign() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        assert_eq!(
            request(
                &h,
                "PUT",
                "/content?profile=work",
                Some("default"),
                payload()
            ),
            Err(403)
        )
    }
    #[test]
    fn foreign_body() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let mut v = payload();
        v["profile"] = "work".into();
        assert_eq!(request(&h, "POST", "", Some("default"), v), Err(403))
    }
    #[test]
    fn unknown_profile() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        assert_eq!(
            request(&h, "POST", "?profile=missing", None, payload()),
            Err(404)
        )
    }
    #[test]
    fn separate() {
        let l = Library::new();
        l.add("demo", "demo");
        let h = editor(&l);
        let b = Library::new();
        let mut h = h;
        h.library.profiles.insert("work".into(), b.profile());
        request(&h, "POST", "", Some("work"), payload()).unwrap();
        assert_eq!(b.changes.get(), 1);
        assert_eq!(l.changes.get(), 0)
    }
}

mod duplicates {
    use super::*;
    #[test]
    fn ambiguous() {
        let l = Library::new();
        let a = l.add("one/demo", "shared");
        let b = l.add("two/demo", "shared");
        let h = editor(&l);
        let mut v = payload();
        v["name"] = "shared".into();
        v["content"] = body("shared", "Details").into();
        assert_ne!(a, b);
        assert_eq!(save(&h, v), Err(409))
    }
    #[test]
    fn exact() {
        let l = Library::new();
        let a = l.add("one/demo", "shared");
        let b = l.add("two/demo", "shared");
        let h = editor(&l);
        let mut v = payload();
        v["name"] = "shared".into();
        v["content"] = body("shared", "Details").into();
        let original = fs::read(b.join("SKILL.md")).unwrap();
        v["path"] = json!(a);
        save(&h, v).unwrap();
        assert_eq!(fs::read(b.join("SKILL.md")).unwrap(), original)
    }
    #[test]
    fn second() {
        let l = Library::new();
        let a = l.add("one/demo", "shared");
        let b = l.add("two/demo", "shared");
        let h = editor(&l);
        let mut v = payload();
        v["name"] = "shared".into();
        v["content"] = body("shared", "Details").into();
        let original = fs::read(a.join("SKILL.md")).unwrap();
        v["path"] = json!(b);
        save(&h, v).unwrap();
        assert_eq!(fs::read(a.join("SKILL.md")).unwrap(), original)
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    #[test]
    fn symlink_dir() {
        use std::os::unix::fs::symlink;
        let l = Library::new();
        let h = editor(&l);
        symlink(l.root.0.join("missing"), l.dir().join("demo")).unwrap();
        assert_eq!(create(&h, payload()), Err(400))
    }
    #[test]
    fn symlink_file() {
        use std::os::unix::fs::symlink;
        let l = Library::new();
        let h = editor(&l);
        l.root.write("other", "text");
        fs::create_dir(l.dir().join("demo")).unwrap();
        symlink(l.root.0.join("other"), l.dir().join("demo/SKILL.md")).unwrap();
        assert_eq!(save(&h, payload()), Err(404));
        assert_eq!(fs::read_to_string(l.root.0.join("other")).unwrap(), "text")
    }
    #[test]
    fn redirect() {
        use std::os::unix::fs::symlink;
        let l = Library::new();
        let h = editor(&l);
        fs::create_dir(l.root.0.join("other")).unwrap();
        symlink(l.root.0.join("other"), l.dir().join("dev")).unwrap();
        let mut v = payload();
        v["category"] = "dev".into();
        assert_eq!(create(&h, v), Err(400));
        assert!(!l.root.0.join("other/demo").exists())
    }
}
