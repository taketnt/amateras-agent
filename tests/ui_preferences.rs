use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    ui_preferences::{self as store, Changes, Snapshot, WriteError},
    web_routers::ui_preferences::Preferences,
    web_server_app::{App, Request},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, SystemTime},
};

const THEME: &str = "amateras.desktop.theme";
const OTHER: &str = "amateras-desktop-sidebar";
const URL: &str = "/api/ui-preferences";
const ORIGIN: &str = "https://app.example";
struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "prefs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn file(&self) -> PathBuf {
        store::store_path(Some(&self.0)).unwrap()
    }
    fn host(&self) -> Preferences {
        Preferences::new(self.file())
    }
    fn lock(&self) -> PathBuf {
        self.0.join("ui-preferences.json.lock")
    }
    fn patch(&self, body: Value) -> Value {
        self.host().patch(&body).unwrap()
    }
    fn set(&self, text: &str) -> Value {
        self.patch(json!({"values":{(THEME):text}}))
    }
    fn read(&self) -> Value {
        self.host().get().unwrap()
    }
    fn backups(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .map(|e| e.path())
            .collect()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn changes(key: &str, v: &str) -> Changes {
    Changes::from([(key.into(), Some(v.into()))])
}
mod documents {
    use super::*;
    #[test]
    fn missing() {
        let h = Home::new();
        assert_eq!(h.read(), json!({"exists":false,"revision":0,"values":{}}));
        assert!(!h.file().exists())
    }
    #[test]
    fn empty_patch() {
        let h = Home::new();
        assert_eq!(h.patch(json!({})), h.read());
        assert!(!h.file().exists());
        assert!(!h.lock().exists())
    }
    #[test]
    fn first() {
        let h = Home::new();
        let v = h.set("dark");
        assert_eq!(v["revision"], 1);
        assert_eq!(v["exists"], true);
        let id = v["generation"].as_str().unwrap();
        assert_eq!(id.len(), 16);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(h.read(), v);
        let raw: Value = serde_json::from_slice(&fs::read(h.file()).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert!(raw.get("exists").is_none())
    }
    #[test]
    fn generation() {
        let h = Home::new();
        let a = h.set("a");
        let b = h.set("b");
        assert_eq!(a["generation"], b["generation"]);
        assert_eq!(b["revision"], 2)
    }
    #[test]
    fn recreate() {
        let h = Home::new();
        let a = h.set("a");
        fs::remove_file(h.file()).unwrap();
        assert_ne!(h.set("b")["generation"], a["generation"])
    }
    #[test]
    fn identical() {
        let h = Home::new();
        let a = h.set("a");
        let raw = fs::read(h.file()).unwrap();
        assert_eq!(a, h.set("a"));
        assert_eq!(raw, fs::read(h.file()).unwrap())
    }
    #[test]
    fn null_deletes() {
        let h = Home::new();
        h.set("a");
        let v = h.patch(json!({"values":{(THEME):null}}));
        assert_eq!(v["values"], json!({}));
        assert_eq!(v["exists"], true);
        assert_eq!(v["revision"], 2)
    }
    #[test]
    fn delete_missing() {
        let h = Home::new();
        h.patch(json!({"values":{(THEME):null}}));
        assert!(!h.file().exists())
    }
    #[test]
    fn seed() {
        let h = Home::new();
        h.set("a");
        let v = h.patch(json!({"seed":true,"values":{(THEME):"b",(OTHER):"y"}}));
        assert_eq!(v["values"], json!({(THEME):"a",(OTHER):"y"}))
    }
    #[test]
    fn seed_cannot_delete() {
        let h = Home::new();
        let a = h.set("a");
        assert_eq!(a, h.patch(json!({"seed":true,"values":{(THEME):null}})))
    }
    #[test]
    fn seed_missing() {
        let h = Home::new();
        let v = h.patch(json!({"seed":true,"values":{(OTHER):"", (THEME):null}}));
        assert_eq!(v["values"], json!({(OTHER):""}))
    }
    #[test]
    fn unicode() {
        let h = Home::new();
        let v=h.patch(json!({"values":{"hermes.desktop.表示":"文\n字🦀","hermes-desktop-1":"a","hermes-onboarding-step":"2"}}));
        assert_eq!(h.read(), v)
    }
    #[test]
    fn missing_parent() {
        let h = Home::new();
        let p = h.0.join("dir/child/ui-preferences.json");
        let snap =
            store::write_preferences(&p, &changes(THEME, "a"), &Changes::new(), false).unwrap();
        assert_eq!(snap, store::read_preferences(&p).unwrap())
    }
    #[test]
    fn bom() {
        let h = Home::new();
        fs::write(
            h.file(),
            "\u{feff}{\"revision\":4,\"generation\":\"g\",\"values\":{\"old\":\"kept\"}}",
        )
        .unwrap();
        let r = h.set("a");
        assert_eq!(r["generation"], "g");
        assert_eq!(r["revision"], 5);
        assert_eq!(r["values"]["old"], "kept")
    }
    #[test]
    fn legacy() {
        let h = Home::new();
        fs::write(
            h.file(),
            r#"{"revision":"4","generation":false,"values":{"old":"ok","bad":1}}"#,
        )
        .unwrap();
        assert_eq!(
            h.read(),
            json!({"exists":true,"values":{"old":"ok"},"generation":"","revision":0})
        );
        assert_eq!(h.set("a")["revision"], 1)
    }
    #[test]
    fn overflow() {
        let h = Home::new();
        fs::write(h.file(), json!({"revision":u64::MAX}).to_string()).unwrap();
        assert_eq!(h.host().patch(&json!({"values":{(THEME):"a"}})), Err(400));
        assert_eq!(h.read()["revision"], u64::MAX);
        assert!(!h.lock().exists())
    }
    #[cfg(unix)]
    #[test]
    fn private() {
        use std::os::unix::fs::PermissionsExt;
        let h = Home::new();
        h.set("a");
        fs::set_permissions(h.file(), fs::Permissions::from_mode(0o644)).unwrap();
        h.set("b");
        assert_eq!(
            fs::metadata(h.file()).unwrap().permissions().mode() & 0o777,
            0o600
        )
    }
}
mod rebase {
    use super::*;
    fn merge(base: Value, remote: Value, mine: Value) -> Value {
        let h = Home::new();
        h.set(&remote.to_string());
        let v = h
            .patch(json!({"values":{(THEME):mine.to_string()},"bases":{(THEME):base.to_string()}}));
        serde_json::from_str(v["values"][THEME].as_str().unwrap()).unwrap()
    }
    #[test]
    fn list_union() {
        assert_eq!(
            merge(json!([1]), json!([1, 2]), json!([1, 3])),
            json!([1, 3, 2])
        )
    }
    #[test]
    fn list_both_delete() {
        assert_eq!(
            merge(json!([1, 2, 3]), json!([2, 3]), json!([1, 3])),
            json!([3])
        )
    }
    #[test]
    fn list_reorder() {
        assert_eq!(
            merge(json!([1, 2]), json!([2, 1, 3]), json!([1, 2, 4])),
            json!([2, 1, 3, 4])
        )
    }
    #[test]
    fn overlap() {
        assert_eq!(
            merge(json!([]), json!([1, 2]), json!([2, 3])),
            json!([2, 3, 1])
        )
    }
    #[test]
    fn record_union() {
        assert_eq!(
            merge(json!({}), json!({"theme":"dark"}), json!({"font":12})),
            json!({"theme":"dark","font":12})
        )
    }
    #[test]
    fn record_delete() {
        assert_eq!(
            merge(
                json!({"a":1,"b":2}),
                json!({"a":1,"b":3,"c":4}),
                json!({"b":2})
            ),
            json!({"b":3,"c":4})
        )
    }
    #[test]
    fn record_conflict() {
        assert_eq!(
            merge(json!({"a":1}), json!({"a":2}), json!({"a":3})),
            json!({"a":3})
        )
    }
    #[test]
    fn incompatible() {
        assert_eq!(merge(json!({}), json!([2]), json!({"a":3})), json!({"a":3}))
    }
    #[test]
    fn scalar() {
        assert_eq!(merge(json!(1), json!(2), json!(3)), json!(3))
    }
    #[test]
    fn raw() {
        let h = Home::new();
        h.set("light");
        let v = h.patch(json!({"values":{(THEME):"dark"},"bases":{(THEME):"auto"}}));
        assert_eq!(v["values"][THEME], "dark")
    }
    #[test]
    fn null_base() {
        let h = Home::new();
        h.set("[1]");
        let v = h.patch(json!({"values":{(THEME):"[2]"},"bases":{(THEME):null}}));
        assert_eq!(v["values"][THEME], "[2,1]")
    }
    #[test]
    fn deleted_elsewhere() {
        let h = Home::new();
        let v = h.patch(json!({"values":{(THEME):"[1,2]"},"bases":{(THEME):"[1]"}}));
        assert_eq!(v["values"][THEME], "[2]")
    }
    #[test]
    fn ignored_if_seed() {
        let h = Home::new();
        h.set("[1]");
        let v = h.patch(json!({"values":{(THEME):"[2]"},"bases":{(THEME):null},"seed":true}));
        assert_eq!(v["values"][THEME], "[1]")
    }
}

mod integrity {
    use super::*;
    fn corrupt(raw: &[u8]) {
        let h = Home::new();
        fs::write(h.file(), raw).unwrap();
        assert_eq!(h.read()["exists"], false);
        assert!(h.backups().is_empty());
        h.patch(json!({}));
        assert_eq!(fs::read(h.file()).unwrap(), raw);
        let v = h.set("ok");
        assert_eq!(v["revision"], 1);
        let b = h.backups();
        assert_eq!(b.len(), 1);
        assert_eq!(fs::read(&b[0]).unwrap(), raw);
        h.set("next");
        assert_eq!(h.backups(), b);
    }
    #[test]
    fn invalid_utf8() {
        corrupt(&[0xff, 0xfe, 0x81])
    }
    #[test]
    fn array() {
        corrupt(b"[1]")
    }
    #[test]
    fn empty() {
        corrupt(b"")
    }
    #[test]
    fn truncated() {
        corrupt(b"{\"x\":")
    }
    #[test]
    fn inaccessible() {
        let h = Home::new();
        fs::create_dir(h.file()).unwrap();
        assert_eq!(h.host().get(), Err(503));
        assert_eq!(h.host().patch(&json!({"values":{(THEME):"x"}})), Err(503));
        assert!(h.file().is_dir());
        assert!(h.backups().is_empty())
    }
    fn stale(path: &Path) {
        fs::File::open(path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(30))
            .unwrap()
    }
    #[test]
    fn lost_writer() {
        let h = Home::new();
        fs::create_dir(h.lock()).unwrap();
        fs::write(h.lock().join("owner"), "old").unwrap();
        stale(&h.lock());
        h.set("new");
        assert_eq!(h.read()["values"][THEME], "new");
        assert!(!h.lock().exists());
    }
    #[test]
    fn interrupted_reaper() {
        for owner in [true, false] {
            let h = Home::new();
            fs::create_dir(h.lock()).unwrap();
            fs::write(h.lock().join("retiring"), "old").unwrap();
            if owner {
                fs::hard_link(h.lock().join("retiring"), h.lock().join("owner")).unwrap();
            }
            stale(&h.lock());
            h.set("new");
            assert!(!h.lock().exists());
            assert_eq!(h.read()["values"][THEME], "new");
        }
    }
    #[test]
    fn missing_owner() {
        let h = Home::new();
        fs::create_dir(h.lock()).unwrap();
        stale(&h.lock());
        h.set("new");
        assert!(!h.lock().exists())
    }
    #[test]
    fn lock_file() {
        let h = Home::new();
        fs::write(h.lock(), "keep").unwrap();
        assert_eq!(h.host().patch(&json!({})), Err(503));
        assert_eq!(fs::read_to_string(h.lock()).unwrap(), "keep")
    }
    #[test]
    fn read_during_write() {
        let h = Home::new();
        let v = h.set("old");
        fs::create_dir(h.lock()).unwrap();
        assert_eq!(h.read(), v)
    }
    #[test]
    fn wait_for_owner() {
        let h = Home::new();
        fs::create_dir(h.lock()).unwrap();
        let path = h.file();
        let thread = std::thread::spawn(move || {
            store::write_preferences(&path, &changes(THEME, "new"), &Changes::new(), false)
        });
        fs::write(
            h.file(),
            json!({"values":{(OTHER):"old"},"revision":3}).to_string(),
        )
        .unwrap();
        fs::remove_dir(h.lock()).unwrap();
        let v = thread.join().unwrap().unwrap();
        assert_eq!(v.values[OTHER], "old");
        assert_eq!(v.revision, 4)
    }
    #[test]
    fn busy() {
        let h = Home::new();
        let a = h.set("a");
        fs::create_dir(h.lock()).unwrap();
        fs::write(h.lock().join("owner"), "other").unwrap();
        assert_eq!(
            store::write_preferences(&h.file(), &changes(THEME, "b"), &Changes::new(), false),
            Err(WriteError::Busy)
        );
        assert_eq!(h.read(), a);
        assert_eq!(fs::read_to_string(h.lock().join("owner")).unwrap(), "other")
    }
    #[cfg(unix)]
    #[test]
    fn link() {
        let h = Home::new();
        let target = h.0.join("other");
        fs::write(&target, "secret").unwrap();
        std::os::unix::fs::symlink(&target, h.file()).unwrap();
        assert_eq!(h.host().get(), Err(503));
        assert_eq!(h.host().patch(&json!({"values":{(THEME):"x"}})), Err(503));
        assert_eq!(fs::read_to_string(target).unwrap(), "secret")
    }
    #[cfg(unix)]
    #[test]
    fn linked_lock() {
        let h = Home::new();
        std::os::unix::fs::symlink(&h.0, h.lock()).unwrap();
        assert_eq!(h.host().patch(&json!({})), Err(503));
        assert!(!h.0.join("owner").exists())
    }
    #[cfg(unix)]
    #[test]
    fn linked_owner() {
        let h = Home::new();
        fs::create_dir(h.lock()).unwrap();
        std::os::unix::fs::symlink(h.0.join("unrelated"), h.lock().join("owner")).unwrap();
        stale(&h.lock());
        assert_eq!(h.host().patch(&json!({})), Err(503));
        assert!(h.lock().join("owner").is_symlink())
    }
    #[test]
    fn concurrent_updates() {
        let h = Home::new();
        let gate = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for i in 0..8 {
                let gate = &gate;
                let h = &h;
                scope.spawn(move || {
                    gate.wait();
                    h.patch(json!({"values":{(format!("amateras.desktop.key{i}")):i.to_string()}}))
                });
            }
        });
        let v = h.read();
        assert_eq!(v["revision"], 8);
        assert_eq!(v["values"].as_object().unwrap().len(), 8);
        assert_eq!(fs::read_dir(&h.0).unwrap().count(), 1)
    }
    #[test]
    fn concurrent_lists() {
        let h = Home::new();
        h.set("[]");
        std::thread::scope(|scope| {
            for i in 0..6 {
                let h = &h;
                scope.spawn(move || {
                    h.patch(json!({"values":{(THEME):format!("[{i}]")},"bases":{(THEME):"[]"}}))
                });
            }
        });
        let mut list: Vec<usize> =
            serde_json::from_str(h.read()["values"][THEME].as_str().unwrap()).unwrap();
        list.sort_unstable();
        assert_eq!(list, [0, 1, 2, 3, 4, 5])
    }
}
mod constraints {
    use super::*;
    fn invalid(v: Value, code: u16) {
        let h = Home::new();
        assert_eq!(h.host().patch(&v), Err(code));
        assert!(!h.file().exists());
        assert!(!h.lock().exists())
    }
    #[test]
    fn bad_seed() {
        invalid(json!({"seed":1}), 422)
    }
    #[test]
    fn missing_object() {
        invalid(json!([]), 422)
    }
    #[test]
    fn nested() {
        invalid(json!({"values":{(THEME):{"nested":true}}}), 422)
    }
    #[test]
    fn invalid_bases() {
        invalid(json!({"bases":{"k":false}}), 422)
    }
    #[test]
    fn invalid_prefix() {
        invalid(json!({"values":{"secret":"x"}}), 400)
    }
    #[test]
    fn bases_prefix() {
        invalid(json!({"bases":{"secret":null}}), 400)
    }
    #[test]
    fn partial_patch() {
        invalid(json!({"values":{(THEME):"ok","zzz":null}}), 400)
    }
    #[test]
    fn long_key() {
        invalid(
            json!({"values":{(format!("{THEME}{}","a".repeat(256))):"x"}}),
            400,
        )
    }
    #[test]
    fn unicode_key() {
        let h = Home::new();
        let name = format!("{THEME}{}", "猫".repeat(256 - THEME.len()));
        assert_eq!(
            h.patch(json!({"values":{(name.clone()):"x"}}))["values"][name],
            "x"
        )
    }
    #[test]
    fn long_value() {
        invalid(
            json!({"values":{(THEME):"a".repeat(store::MAX_VALUE_CHARS+1)}}),
            400,
        )
    }
    #[test]
    fn unicode_value() {
        let h = Home::new();
        let s = "🦀".repeat(store::MAX_VALUE_CHARS);
        assert_eq!(h.set(&s)["values"][THEME], s)
    }
    #[test]
    fn key_count() {
        let h = Home::new();
        let map: Changes = (0..store::MAX_KEYS)
            .map(|i| (format!("{THEME}{i}"), Some("x".into())))
            .collect();
        let v = store::write_preferences(&h.file(), &map, &Changes::new(), false).unwrap();
        assert_eq!(h.host().patch(&json!({"values":{(THEME):"y"}})), Err(400));
        assert_eq!(h.read(), v.response())
    }
    #[test]
    fn full() {
        let map: Changes = (0..8)
            .map(|i| {
                (
                    format!("{THEME}{i}"),
                    Some("x".repeat(store::MAX_VALUE_CHARS)),
                )
            })
            .collect();
        assert!(
            store::replacement(&Snapshot::default(), &map, &Changes::new(), false, "g").is_err()
        )
    }
    #[test]
    fn merged_size() {
        let h = Home::new();
        let a = h.set(&json!(["a".repeat(150000)]).to_string());
        let b = json!({"values":{(THEME):json!(["b".repeat(150000)]).to_string()},"bases":{(THEME):"[]"}});
        assert_eq!(h.host().patch(&b), Err(400));
        assert_eq!(a, h.read())
    }
}

mod web {
    use super::*;
    fn person(source: Source) -> Principal {
        Principal {
            user: "alice".into(),
            provider: "local".into(),
            source,
            profile: None,
            local_owner: false,
        }
    }
    fn request<'a>(method: &'a str, who: Option<&'a Principal>) -> Request<'a> {
        Request {
            method,
            target: URL,
            host: "app.example",
            origin: Some(ORIGIN),
            length: None,
            content_type: Some("application/json"),
            principal: who,
        }
    }
    fn call(h: &Home, r: Request<'_>, b: Value) -> Result<Value, u16> {
        let data = if b.is_null() {
            String::new()
        } else {
            b.to_string()
        };
        App::new(ORIGIN, "", 1_048_576, "webapp")
            .unwrap()
            .dispatch(r, data.as_bytes(), &h.host())
    }
    fn body() -> Value {
        json!({"values":{(THEME):"dark"}})
    }
    #[test]
    fn session() {
        let h = Home::new();
        let p = person(Source::Session);
        let saved = call(&h, request("PATCH", Some(&p)), body()).unwrap();
        assert_eq!(saved["values"][THEME], "dark");
        assert_eq!(
            call(&h, request("GET", Some(&p)), Value::Null).unwrap(),
            saved
        )
    }
    #[test]
    fn anonymous() {
        let h = Home::new();
        assert_eq!(call(&h, request("PATCH", None), body()), Err(401));
        assert!(!h.file().exists())
    }
    #[test]
    fn missing_origin() {
        let h = Home::new();
        let p = person(Source::Session);
        let mut r = request("PATCH", Some(&p));
        r.origin = None;
        assert_eq!(call(&h, r, body()), Err(403));
        assert!(!h.file().exists())
    }
    #[test]
    fn foreign_origin() {
        let h = Home::new();
        let p = person(Source::Session);
        let mut r = request("PATCH", Some(&p));
        r.origin = Some("https://elsewhere.example");
        assert!(call(&h, r, body()).is_err());
        assert!(!h.file().exists())
    }
    #[test]
    fn peer() {
        let h = Home::new();
        assert_eq!(
            call(&h, request("GET", Some(&person(Source::Peer))), Value::Null),
            Err(403)
        )
    }
    #[test]
    fn room() {
        let h = Home::new();
        assert_eq!(
            call(
                &h,
                request("GET", Some(&person(Source::RoomGrant))),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn native() {
        let h = Home::new();
        let p = person(Source::Native);
        let mut r = request("GET", Some(&p));
        r.origin = None;
        assert_eq!(call(&h, r, Value::Null).unwrap(), h.read())
    }
    #[test]
    fn wrong_surface() {
        let h = Home::new();
        let p = person(Source::Session);
        let app = App::new(ORIGIN, "", 1024, "gateway").unwrap();
        assert_eq!(
            app.dispatch(request("GET", Some(&p)), &[][..], &h.host()),
            Err(404)
        )
    }
    #[test]
    fn denied_other_service() {
        let h = Home::new();
        let p = person(Source::Session);
        let mut r = request("GET", Some(&p));
        r.target = "/api/sessions";
        assert!(call(&h, r, Value::Null).is_err())
    }
    #[test]
    fn missing_body() {
        assert_eq!(
            call(
                &Home::new(),
                request("PATCH", Some(&person(Source::Session))),
                Value::Null
            ),
            Err(422)
        )
    }
    #[test]
    fn wrong_mime() {
        let p = person(Source::Session);
        let mut r = request("PATCH", Some(&p));
        r.content_type = Some("text/plain");
        assert_eq!(call(&Home::new(), r, body()), Err(415))
    }
    #[test]
    fn invalid_payload() {
        assert_eq!(
            call(
                &Home::new(),
                request("PATCH", Some(&person(Source::Session))),
                json!({"values":[]})
            ),
            Err(422)
        )
    }
    #[test]
    fn invalid_key() {
        assert_eq!(
            call(
                &Home::new(),
                request("PATCH", Some(&person(Source::Session))),
                json!({"values":{"not.a.preference":"x"}})
            ),
            Err(400)
        )
    }
}
