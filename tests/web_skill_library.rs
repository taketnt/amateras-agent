#[path = "web_skills/support.rs"]
mod support;
use serde_json::{json, Value};
use std::fs;
use support::{get, put, request, Library};
fn lock(lib: &Library, on: bool) -> Result<Value, u16> {
    put(&lib.host(), "/lock", json!({"name":"hello","locked":on}))
}
fn toggle(lib: &Library, on: bool) -> Result<Value, u16> {
    put(&lib.host(), "/toggle", json!({"name":"hello","enabled":on}))
}
fn row(lib: &Library) -> Value {
    get(&lib.host(), "").unwrap()[0].take()
}

mod listing {
    use super::*;
    #[test]
    fn name() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(row(&l)["name"], "hello")
    }
    #[test]
    fn category() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(row(&l)["category"], "example")
    }
    #[test]
    fn description() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(row(&l)["description"], "Example hello")
    }
    #[test]
    fn path() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(row(&l)["path"], json!(l.dir().join("example/demo")))
    }
    #[test]
    fn agent() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(row(&l)["provenance"], "agent")
    }
    #[test]
    fn initial() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(row(&l)["locked"], false);
        assert_eq!(row(&l)["enabled"], true)
    }
    #[test]
    fn usage() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write(
            "skills/.usage.json",
            json!({"hello":{"use_count":4,"view_count":3,"patch_count":2}}).to_string(),
        );
        assert_eq!(row(&l)["usage"], 9)
    }
    #[test]
    fn folder_key() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write(
            "skills/.usage.json",
            json!({"demo":{"locked":true,"view_count":1}}).to_string(),
        );
        assert_eq!(row(&l)["locked"], true);
        assert_eq!(row(&l)["usage"], 0)
    }
    #[test]
    fn manifest() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write("skills/.bundled_manifest", "hello:abc");
        assert_eq!(row(&l)["provenance"], "bundled")
    }
    #[test]
    fn suppressed() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let mut p = l.profile();
        p.suppressed.insert("hello".into());
        assert_eq!(p.list().unwrap()[0]["provenance"], "bundled")
    }
    #[test]
    fn hub() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write(
            "skills/.hub/lock.json",
            json!({"installed":{"hello":{}}}).to_string(),
        );
        assert_eq!(row(&l)["provenance"], "hub")
    }
    #[test]
    fn mapped() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write(
            "skills/.hub/lock.json",
            json!({"installed":{"alias":{"install_path":"example/demo"}}}).to_string(),
        );
        assert_eq!(row(&l)["provenance"], "hub")
    }
    #[test]
    fn priority() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write("skills/.bundled_manifest", "hello");
        l.root.write(
            "skills/.hub/lock.json",
            json!({"installed":{"hello":{}}}).to_string(),
        );
        assert_eq!(row(&l)["provenance"], "hub")
    }
    #[test]
    fn unsafe_path() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write(
            "skills/.hub/lock.json",
            json!({"installed":{"alias":{"install_path":"../other"}}}).to_string(),
        );
        assert_eq!(row(&l)["provenance"], "agent")
    }
    #[test]
    fn bad_lock() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write("skills/.hub/lock.json", "{");
        assert_eq!(row(&l)["provenance"], "agent")
    }
    #[test]
    fn bad_usage() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write("skills/.usage.json", "{");
        assert_eq!(row(&l)["usage"], 0)
    }
    #[test]
    fn disabled() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.settings.replace(json!({"skills":{"disabled":["hello"]}}));
        assert_eq!(row(&l)["enabled"], false)
    }
    #[test]
    fn essential() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.settings.replace(json!({"skills":{"disabled":["hello"]}}));
        let mut p = l.profile();
        p.essential.insert("hello".into());
        assert_eq!(p.list().unwrap()[0]["enabled"], true)
    }
    #[test]
    fn revoked() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let mut p = l.profile();
        p.revoked.insert("example/demo".into(), "removed".into());
        let v = p.list().unwrap();
        assert_eq!(v[0]["description"], "removed");
        assert_eq!(v[0]["revoked"], "removed");
        assert_eq!(v[0]["enabled"], false)
    }
    #[test]
    fn policy() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let mut p = l.profile();
        p.availability.revoked.insert("hello".into());
        assert_eq!(p.list().unwrap()[0]["revoked"], "Revoked")
    }
    #[test]
    fn dedup() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let mut p = l.profile();
        p.roots.external.push(l.dir());
        assert_eq!(p.list().unwrap().as_array().unwrap().len(), 1)
    }
}

mod discovery {
    use super::*;
    #[test]
    fn empty() {
        let l = Library::new();
        assert_eq!(get(&l.host(), "").unwrap(), json!([]))
    }
    #[test]
    fn external() {
        let l = Library::new();
        l.root.write("external/x/SKILL.md", "External");
        let mut p = l.profile();
        p.roots.external.push(l.root.0.join("external"));
        assert_eq!(p.list().unwrap()[0]["provenance"], "external")
    }
    #[test]
    fn hidden() {
        let l = Library::new();
        l.add(".internal", "hello");
        assert_eq!(get(&l.host(), "").unwrap(), json!([]))
    }
    #[test]
    fn support_files() {
        let l = Library::new();
        l.add("demo/references/foo", "hello");
        assert_eq!(get(&l.host(), "").unwrap(), json!([]))
    }
    #[test]
    fn malformed() {
        let l = Library::new();
        l.root.write("skills/demo/SKILL.md", "---\nname: missing");
        assert_eq!(get(&l.host(), "").unwrap(), json!([]))
    }
    #[test]
    fn encoding() {
        let l = Library::new();
        l.root.write("skills/demo/SKILL.md", [255]);
        assert_eq!(get(&l.host(), "").unwrap(), json!([]))
    }
    #[test]
    fn large() {
        let l = Library::new();
        l.root.write("skills/demo/SKILL.md", "a".repeat(1048577));
        assert_eq!(get(&l.host(), "").unwrap(), json!([]))
    }
    #[test]
    fn bom() {
        let l = Library::new();
        l.root.write("skills/demo/SKILL.md", "\u{feff}Hello");
        assert_eq!(
            get(&l.host(), "/content?name=demo").unwrap()["content"],
            "Hello"
        )
    }
    #[test]
    fn project() {
        let l = Library::new();
        l.root.write("app/.git/HEAD", "");
        l.root
            .write("app/.agents/skills/project/SKILL.md", "project");
        let mut p = l.profile();
        let d = l.root.0.join("app");
        p.roots.cwd = Some(d.clone());
        p.roots.trusted_projects.insert(d);
        assert_eq!(p.list().unwrap()[0]["name"], "project");
        assert_eq!(p.content("project", None), Err(404))
    }
    #[test]
    fn hardlink() {
        let l = Library::new();
        l.root.write("outside", "private");
        fs::create_dir(l.dir().join("x")).unwrap();
        fs::hard_link(l.root.0.join("outside"), l.dir().join("x/SKILL.md")).unwrap();
        assert_eq!(get(&l.host(), "").unwrap(), json!([]))
    }
}

mod content {
    use super::*;
    #[test]
    fn declared() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert!(get(&l.host(), "/content?name=hello").unwrap()["content"]
            .as_str()
            .unwrap()
            .ends_with("Body of example/demo"))
    }
    #[test]
    fn folder() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert!(get(&l.host(), "/content?name=demo").unwrap()["content"]
            .as_str()
            .unwrap()
            .ends_with("Body of example/demo"))
    }
    #[test]
    fn relative() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert!(
            get(&l.host(), "/content?name=example/demo").unwrap()["content"]
                .as_str()
                .unwrap()
                .ends_with("Body of example/demo")
        )
    }
    #[test]
    fn exact() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let dir = l.dir().join("example/demo");
        assert_eq!(
            l.profile().content("alias", dir.to_str()).unwrap()["path"],
            json!(dir.join("SKILL.md"))
        )
    }
    #[test]
    fn missing() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(get(&l.host(), "/content?name=other"), Err(404))
    }
    #[test]
    fn missing_name() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(get(&l.host(), "/content"), Err(422))
    }
    #[test]
    fn foreign() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(l.profile().content("hello", l.root.0.to_str()), Err(404))
    }
    #[test]
    fn ambiguous() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.add("other/demo", "hello");
        assert_eq!(get(&l.host(), "/content?name=hello"), Err(409))
    }
    #[test]
    fn ambiguous_folder() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.add("other/demo", "world");
        assert_eq!(get(&l.host(), "/content?name=demo"), Err(409))
    }
    #[test]
    fn select() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let path = l.add("other/demo", "hello");
        assert!(
            l.profile().content("hello", path.to_str()).unwrap()["content"]
                .as_str()
                .unwrap()
                .ends_with("other/demo")
        )
    }
    #[test]
    fn locked() {
        let l = Library::new();
        l.add("example/demo", "hello");
        lock(&l, true).unwrap();
        assert!(get(&l.host(), "/content?name=hello").is_ok())
    }
    #[test]
    fn disabled() {
        let l = Library::new();
        l.add("example/demo", "hello");
        toggle(&l, false).unwrap();
        assert!(get(&l.host(), "/content?name=hello").is_ok())
    }
}

mod settings {
    use super::*;
    #[test]
    fn lock_folder() {
        let l = Library::new();
        l.add("example/demo", "hello");
        lock(&l, true).unwrap();
        assert_eq!(row(&l)["locked"], true)
    }
    #[test]
    fn unlock() {
        let l = Library::new();
        l.add("example/demo", "hello");
        lock(&l, true).unwrap();
        lock(&l, false).unwrap();
        assert_eq!(row(&l)["locked"], false)
    }
    #[test]
    fn ignore_lock_on_toggle() {
        let l = Library::new();
        l.add("example/demo", "hello");
        lock(&l, true).unwrap();
        toggle(&l, false).unwrap();
        assert_eq!(row(&l)["locked"], true)
    }
    #[test]
    fn no_lock_missing() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(
            put(&l.host(), "/lock", json!({"name":"other","locked":true})),
            Err(404)
        )
    }
    #[test]
    fn ambiguous() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.add("other/demo", "hello");
        assert_eq!(lock(&l, true), Err(409))
    }
    #[test]
    fn broken() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.root.write("skills/.usage.json", "[");
        assert_eq!(lock(&l, true), Err(500));
        assert_eq!(
            fs::read_to_string(l.dir().join(".usage.json")).unwrap(),
            "["
        )
    }
    #[test]
    fn disable() {
        let l = Library::new();
        l.add("example/demo", "hello");
        toggle(&l, false).unwrap();
        assert_eq!(row(&l)["enabled"], false)
    }
    #[test]
    fn restore() {
        let l = Library::new();
        l.add("example/demo", "hello");
        toggle(&l, false).unwrap();
        toggle(&l, true).unwrap();
        assert_eq!(row(&l)["enabled"], true)
    }
    #[test]
    fn idempotent() {
        let l = Library::new();
        l.add("example/demo", "hello");
        toggle(&l, false).unwrap();
        toggle(&l, false).unwrap();
        assert_eq!(l.settings.borrow()["skills"]["disabled"], json!(["hello"]));
    }
    #[test]
    fn preserved() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.settings
            .replace(json!({"other":1,"skills":{"platform_disabled":{"a":["x"]}}}));
        toggle(&l, false).unwrap();
        assert_eq!(
            l.settings.borrow()["skills"]["platform_disabled"]["a"],
            json!(["x"])
        );
        assert_eq!(l.settings.borrow()["other"], 1);
    }
    #[test]
    fn broken_config() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.settings.replace(json!({"skills":1}));
        assert_eq!(toggle(&l, false), Err(500))
    }
    #[test]
    fn conflict() {
        let l = Library::new();
        l.add("example/demo", "hello");
        l.fail.set(true);
        assert_eq!(toggle(&l, false), Err(503));
        assert_eq!(row(&l)["enabled"], true)
    }
    #[test]
    fn path() {
        let l = Library::new();
        l.add("example/demo", "hello");
        put(
            &l.host(),
            "/toggle",
            json!({"name":"alias","path":l.dir().join("example/demo"),"enabled":false}),
        )
        .unwrap();
        assert_eq!(row(&l)["enabled"], false)
    }
    #[test]
    fn unknown_path() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(
            put(
                &l.host(),
                "/toggle",
                json!({"name":"hello","path":"elsewhere","enabled":true})
            ),
            Err(404)
        )
    }
    #[test]
    fn revoked() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let mut h = l.host();
        h.profiles
            .get_mut("default")
            .unwrap()
            .revoked
            .insert("hello".into(), "gone".into());
        assert_eq!(
            put(&h, "/toggle", json!({"name":"hello","enabled":true})),
            Err(409)
        )
    }
    #[test]
    fn revoked_path() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let mut h = l.host();
        h.profiles
            .get_mut("default")
            .unwrap()
            .revoked
            .insert("hello".into(), "gone".into());
        put(
            &h,
            "/toggle",
            json!({"name":"hello","path":l.dir().join("example/demo"),"enabled":false}),
        )
        .unwrap();
        assert_eq!(*l.settings.borrow(), json!({}));
    }
    #[test]
    fn malformed() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(
            put(&l.host(), "/toggle", json!({"name":"hello","enabled":1})),
            Err(422)
        )
    }
    #[test]
    fn invalid() {
        let l = Library::new();
        l.add("example/demo", "hello");
        assert_eq!(
            put(&l.host(), "/lock", json!({"name":"../hello","locked":true})),
            Err(400)
        )
    }
}

mod isolation {
    use super::*;
    #[test]
    fn default_profile() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(get(&h, "").unwrap()[0]["name"], "hello")
    }
    #[test]
    fn work() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(get(&h, "?profile=work").unwrap()[0]["name"], "work")
    }
    #[test]
    fn own() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(
            request(&h, "GET", "", Some("work"), Value::Null).unwrap()[0]["name"],
            "work"
        )
    }
    #[test]
    fn foreign() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(
            request(&h, "GET", "?profile=work", Some("default"), Value::Null),
            Err(403)
        )
    }
    #[test]
    fn unknown() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(get(&h, "?profile=bad"), Err(404))
    }
    #[test]
    fn all() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(get(&h, "?profile=all"), Err(403))
    }
    #[test]
    fn read_only() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        h.writable = false;
        assert_eq!(
            put(&h, "/lock", json!({"name":"hello","locked":true})),
            Err(403)
        )
    }
    #[test]
    fn override_profile() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        put(
            &h,
            "/toggle?profile=default",
            json!({"profile":"work","name":"work","enabled":false}),
        )
        .unwrap();
        assert_eq!(row(&b)["enabled"], false);
        assert_eq!(row(&l)["enabled"], true)
    }
    #[test]
    fn override_denied() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(
            request(
                &h,
                "PUT",
                "/toggle",
                Some("default"),
                json!({"profile":"work","name":"work","enabled":false})
            ),
            Err(403)
        )
    }
    #[test]
    fn query_denied() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(
            request(
                &h,
                "PUT",
                "/lock?profile=work",
                Some("default"),
                json!({"profile":"default","name":"hello","locked":true})
            ),
            Err(403)
        )
    }
    #[test]
    fn cross_path() {
        let l = Library::new();
        l.add("example/demo", "hello");
        let b = Library::new();
        b.add("other", "work");
        let mut h = l.host();
        h.profiles.insert("work".into(), b.profile());
        assert_eq!(
            put(
                &h,
                "/lock",
                json!({"path":b.dir().join("other"),"name":"work","locked":true})
            ),
            Err(404)
        )
    }
}
