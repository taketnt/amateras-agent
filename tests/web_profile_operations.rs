#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::{
    approval::write_approval::{stage_write, MEMORY},
    hermes_cli::{
        web_routers::{_common::ProfileSettings, actions::*, ops::*, save_gate::SaveGate},
        web_server_memory::ProviderInfo,
    },
};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use support::{get, put, request, Unavailable};
struct Profile {
    home: PathBuf,
    config: SaveGate<Value>,
    blocked: Cell<bool>,
    busy: Cell<bool>,
    started: Cell<Option<Maintenance>>,
    unavailable: Option<Unavailable>,
}
impl Drop for Profile {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.home).unwrap()
    }
}
impl Profile {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&dir).unwrap();
        let home = dir.join(format!(
            "profile-ops-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).unwrap();
        Self {
            home,
            config: SaveGate::new(json!({"memory":{"provider":"local","keep":true}})),
            blocked: Cell::new(false),
            busy: Cell::new(false),
            started: Cell::new(None),
            unavailable: None,
        }
    }
    fn write(&self, path: &str, data: &str) {
        let path = self.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap()
    }
    fn populate(&self) {
        self.write("memories/USER.md", "日本");
        self.write("memories/MEMORY.md", "abc");
        self.write("memories/OTHER.md", "keep")
    }
    fn host(&self) -> Operations<'_> {
        Operations {
            profiles: [("home".into(), self as &dyn OperationHost)].into(),
            default_profile: "home",
            writable: true,
            allow_actions: true,
        }
    }
}
impl OperationHost for Profile {
    fn home(&self) -> &Path {
        &self.home
    }
    fn settings(&self) -> &dyn ProfileSettings {
        if let Some(store) = &self.unavailable {
            store
        } else {
            &self.config
        }
    }
    fn providers(&self) -> Result<BTreeMap<String, ProviderInfo>, u16> {
        if self.busy.get() {
            return Err(503);
        }
        Ok([
            (
                "local".into(),
                ProviderInfo {
                    available: !self.blocked.get(),
                    ..Default::default()
                },
            ),
            (
                "remote".into(),
                ProviderInfo {
                    available: true,
                    parked: true,
                    ..Default::default()
                },
            ),
        ]
        .into())
    }
    fn reset(&self, target: &str) -> Result<Value, u16> {
        if self.busy.get() {
            return Err(409);
        }
        reset_builtin(&self.home, target)
    }
    fn start(&self, action: Maintenance) -> Result<Value, u16> {
        if self.busy.get() {
            return Err(409);
        }
        self.started.set(Some(action));
        Ok(json!({"name":action.action(),"argv":action.arguments()}))
    }
}
const MEMORY_API: &str = "memory";
const PROVIDER: &str = "memory/provider";
const RESET: &str = "memory/reset";
const CHECK: &str = "ops/checkpoints";
const PRUNE: &str = "ops/checkpoints/prune";
fn post(h: &Operations<'_>, path: &str, v: Value) -> Result<Value, u16> {
    request(h, "POST", path, None, v)
}
struct Log {
    text: String,
    running: bool,
    exit: Option<i32>,
    missing: bool,
    denied: bool,
}
impl Default for Log {
    fn default() -> Self {
        Self {
            text: "first\nsecond\nlast".into(),
            running: false,
            exit: Some(0),
            missing: false,
            denied: false,
        }
    }
}
impl ActionSource for Log {
    fn observe(&self, name: &str, file: &str) -> Result<Observation<'_>, u16> {
        assert_eq!(action_log(name).as_deref(), Some(file));
        if self.denied {
            return Err(403);
        }
        let p = Progress {
            running: self.running,
            exit_code: self.exit,
            pid: Some(42),
        };
        if self.missing {
            return Ok((p, None));
        }
        Ok((p, Some(Box::new(Cursor::new(self.text.as_bytes())))))
    }
}
fn logs(l: &Log) -> ActionStatus<'_> {
    ActionStatus {
        profiles: [("home".into(), l as &dyn ActionSource)].into(),
        default_profile: "home",
    }
}
const LOG: &str = "actions/doctor/status";

mod memory {
    use super::*;
    #[test]
    fn active() {
        let p = Profile::new();
        let h = p.host();
        let v = get(&h, MEMORY_API).unwrap();
        assert_eq!(v["active"], "local");
        assert_eq!(v["providers"][0]["status"], "ready")
    }
    #[test]
    fn unavailable() {
        let p = Profile::new();
        let h = p.host();
        p.blocked.set(true);
        assert_eq!(
            get(&h, MEMORY_API).unwrap()["providers"][0]["status"],
            "unavailable"
        )
    }
    #[test]
    fn empty() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(
            get(&h, MEMORY_API).unwrap()["builtin_files"],
            json!({"memory":0,"user":0})
        )
    }
    #[test]
    fn sizes() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        assert_eq!(
            get(&h, MEMORY_API).unwrap()["builtin_files"],
            json!({"memory":3,"user":6})
        )
    }
    #[test]
    fn pending() {
        let p = Profile::new();
        let h = p.host();
        stage_write(&p.home, MEMORY, &json!({"action":"add"}), "test", "").unwrap();
        assert_eq!(get(&h, MEMORY_API).unwrap()["pending_count"], 1)
    }
    #[test]
    fn unknown() {
        let p = Profile::new();
        let h = p.host();
        p.config
            .save(|v| v["memory"]["provider"] = "absent".into())
            .unwrap();
        let v = get(&h, MEMORY_API).unwrap();
        assert_eq!(v["providers"][0]["status"], "missing")
    }
    #[test]
    fn core() {
        let p = Profile::new();
        let h = p.host();
        p.config
            .save(|v| v["memory"]["provider"] = "builtin".into())
            .unwrap();
        assert_eq!(get(&h, MEMORY_API).unwrap()["active"], "")
    }
    #[test]
    fn damaged() {
        let p = Profile::new();
        let h = p.host();
        p.config.save(|v| *v = json!([])).unwrap();
        assert_eq!(get(&h, MEMORY_API), Err(503))
    }
    #[test]
    fn offline() {
        let p = Profile::new();
        let h = p.host();
        p.busy.set(true);
        assert_eq!(get(&h, MEMORY_API), Err(503))
    }
    #[test]
    fn unknown_profile() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(get(&h, "memory?profile=other"), Err(404))
    }
    #[test]
    fn all_profiles() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(get(&h, "memory?profile=all"), Err(403))
    }
    #[test]
    fn selected() {
        let p = Profile::new();
        let h = p.host();
        let q = Profile::new();
        q.populate();
        let mut h = h;
        h.profiles.insert("second".into(), &q);
        assert_eq!(
            get(&h, "memory?profile=second").unwrap()["builtin_files"]["user"],
            6
        );
        assert_eq!(get(&h, MEMORY_API).unwrap()["builtin_files"]["user"], 0)
    }
}

mod providers {
    use super::*;
    #[test]
    fn clear() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(
            put(&h, PROVIDER, json!({"provider":"default"})).unwrap(),
            json!({"ok":true,"active":""})
        );
        assert_eq!(
            p.config.load().unwrap()["memory"],
            json!({"provider":"","keep":true})
        )
    }
    #[test]
    fn trim() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(
            put(&h, PROVIDER, json!({"provider":" local "})).unwrap()["active"],
            "local"
        )
    }
    #[test]
    fn disabled() {
        let p = Profile::new();
        let h = p.host();
        p.blocked.set(true);
        assert_eq!(put(&h, PROVIDER, json!({"provider":"local"})), Err(400))
    }
    #[test]
    fn parked() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(put(&h, PROVIDER, json!({"provider":"remote"})), Err(400));
        assert_eq!(p.config.load().unwrap()["memory"]["provider"], "local")
    }
    #[test]
    fn unknown() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(put(&h, PROVIDER, json!({"provider":"else"})), Err(400))
    }
    #[test]
    fn bad() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(put(&h, PROVIDER, json!({"provider":3})), Err(422))
    }
    #[test]
    fn empty() {
        let p = Profile::new();
        let h = p.host();
        p.config.save(|v| *v = json!({})).unwrap();
        put(&h, PROVIDER, json!({"provider":"local"})).unwrap();
        assert_eq!(p.config.load().unwrap()["memory"]["provider"], "local")
    }
    #[test]
    fn malformed() {
        let p = Profile::new();
        let h = p.host();
        p.config.save(|v| v["memory"] = false.into()).unwrap();
        assert_eq!(put(&h, PROVIDER, json!({"provider":"local"})), Err(409))
    }
    #[test]
    fn readonly() {
        let p = Profile::new();
        let h = p.host();
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, PROVIDER, json!({"provider":"builtin"})), Err(403))
    }
    #[test]
    fn offline() {
        let p = Profile::new();
        let h = p.host();
        p.busy.set(true);
        assert_eq!(put(&h, PROVIDER, json!({"provider":"local"})), Err(503))
    }
    #[test]
    fn fallback() {
        let p = Profile::new();
        let h = p.host();
        p.busy.set(true);
        assert_eq!(
            put(&h, PROVIDER, json!({"provider":"None"})).unwrap()["active"],
            ""
        )
    }
    #[test]
    fn scope() {
        let p = Profile::new();
        let h = p.host();
        let q = Profile::new();
        q.blocked.set(true);
        let mut h = h;
        h.profiles.insert("q".into(), &q);
        assert_eq!(
            put(&h, "memory/provider?profile=q", json!({"provider":"local"})),
            Err(400)
        )
    }
    #[test]
    fn cross() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(
            request(
                &h,
                "PUT",
                "memory/provider?profile=other",
                Some("home"),
                json!({"provider":"local"})
            ),
            Err(403)
        )
    }
}

mod persistence {
    use super::*;
    #[test]
    fn locked() {
        let mut p = Profile::new();
        p.unavailable = Some(Unavailable(409));
        assert_eq!(
            put(&p.host(), PROVIDER, json!({"provider":"local"})),
            Err(409)
        )
    }
    #[test]
    fn failed() {
        let mut p = Profile::new();
        p.unavailable = Some(Unavailable(500));
        assert_eq!(
            put(&p.host(), PROVIDER, json!({"provider":"local"})),
            Err(500)
        )
    }
    #[test]
    fn unreadable() {
        let mut p = Profile::new();
        p.unavailable = Some(Unavailable(503));
        assert_eq!(get(&p.host(), MEMORY_API), Err(503))
    }
}

mod reset {
    use super::*;
    #[test]
    fn single() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        let v = post(&h, RESET, json!({"target":"user"})).unwrap();
        assert_eq!(v["deleted"], json!(["USER.md"]));
        assert_eq!(memory_sizes(&p.home).unwrap()["memory"], 3)
    }
    #[test]
    fn memory() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        let v = post(&h, RESET, json!({"target":" MEMORY "})).unwrap();
        assert_eq!(v["deleted"], json!(["MEMORY.md"]));
        assert_eq!(memory_sizes(&p.home).unwrap()["user"], 6)
    }
    #[test]
    fn both() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        let v = post(&h, RESET, json!({})).unwrap();
        assert_eq!(v["deleted"], json!(["MEMORY.md", "USER.md"]));
        assert!(p.home.join("memories/OTHER.md").is_file())
    }
    #[test]
    fn again() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        post(&h, RESET, json!({})).unwrap();
        assert_eq!(
            post(&h, RESET, json!({"target":"ALL"})).unwrap()["deleted"],
            json!([])
        )
    }
    #[test]
    fn empty() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        assert_eq!(
            post(&h, RESET, json!({"target":""})).unwrap()["deleted"]
                .as_array()
                .unwrap()
                .len(),
            2
        )
    }
    #[test]
    fn invalid() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        for id in [" ", "other", "../", "USER.md"] {
            assert_eq!(post(&h, RESET, json!({"target":id})), Err(400))
        }
        assert_eq!(memory_sizes(&p.home).unwrap()["user"], 6)
    }
    #[test]
    fn type_error() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        assert_eq!(post(&h, RESET, json!({"target":false})), Err(422))
    }
    #[test]
    fn denied() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        let mut h = h;
        h.allow_actions = false;
        assert_eq!(post(&h, RESET, json!({})), Err(403))
    }
    #[test]
    fn locked() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        p.busy.set(true);
        assert_eq!(post(&h, RESET, json!({})), Err(409))
    }
    #[test]
    fn readonly() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        let mut h = h;
        h.writable = false;
        assert_eq!(post(&h, RESET, json!({})), Err(403))
    }
    #[test]
    fn ambiguous() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        let q = Profile::new();
        let mut h = h;
        h.profiles.insert("second".into(), &q);
        assert_eq!(post(&h, RESET, json!({})), Err(400));
        assert_eq!(memory_sizes(&p.home).unwrap()["user"], 6)
    }
    #[test]
    fn scoped() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        let q = Profile::new();
        q.populate();
        let mut h = h;
        h.profiles.insert("second".into(), &q);
        post(&h, "memory/reset?profile=second", json!({})).unwrap();
        assert_eq!(memory_sizes(&p.home).unwrap()["user"], 6);
        assert_eq!(memory_sizes(&q.home).unwrap()["user"], 0)
    }
    #[test]
    fn preserve_queue() {
        let p = Profile::new();
        let h = p.host();
        p.populate();
        stage_write(&p.home, MEMORY, &json!({"action":"add"}), "test", "").unwrap();
        post(&h, RESET, json!({})).unwrap();
        assert_eq!(get(&h, MEMORY_API).unwrap()["pending_count"], 1)
    }
}

mod checkpoints {
    use super::*;
    #[test]
    fn empty() {
        let p = Profile::new();
        let h = p.host();
        assert_eq!(
            get(&h, CHECK).unwrap(),
            json!({"sessions":[],"total_bytes":0})
        )
    }
    #[test]
    fn nested() {
        let p = Profile::new();
        let h = p.host();
        p.write("checkpoints/a/dir/file", "hello");
        p.write("checkpoints/a/item", "猫");
        assert_eq!(
            get(&h, CHECK).unwrap(),
            json!({"sessions":[{"session":"a","files":2,"bytes":8}],"total_bytes":8})
        )
    }
    #[test]
    fn sort() {
        let p = Profile::new();
        let h = p.host();
        p.write("checkpoints/z/item", "last");
        p.write("checkpoints/a/item", "first");
        let v = get(&h, CHECK).unwrap();
        assert_eq!(v["sessions"][0]["session"], "a");
        assert_eq!(v["total_bytes"], 9)
    }
    #[test]
    fn root_file() {
        let p = Profile::new();
        let h = p.host();
        p.write("checkpoints/ignore", "ignored");
        assert_eq!(get(&h, CHECK).unwrap()["total_bytes"], 0)
    }
    #[test]
    fn empty_session() {
        let p = Profile::new();
        let h = p.host();
        fs::create_dir_all(p.home.join("checkpoints/blank")).unwrap();
        assert_eq!(get(&h, CHECK).unwrap()["sessions"][0]["files"], 0)
    }
    #[test]
    fn empty_file() {
        let p = Profile::new();
        let h = p.host();
        p.write("checkpoints/z/item", "");
        assert_eq!(get(&h, CHECK).unwrap()["sessions"][0]["files"], 1)
    }
    #[test]
    fn wrong_kind() {
        let p = Profile::new();
        let h = p.host();
        p.write("checkpoints", "not a folder");
        assert_eq!(get(&h, CHECK), Err(403))
    }
    #[test]
    fn readonly() {
        let p = Profile::new();
        let h = p.host();
        let mut h = h;
        h.writable = false;
        assert!(get(&h, CHECK).is_ok());
        assert_eq!(post(&h, PRUNE, Value::Null), Err(403))
    }
    #[test]
    fn no_start() {
        let p = Profile::new();
        let h = p.host();
        get(&h, CHECK).unwrap();
        assert!(p.started.get().is_none())
    }
}

mod maintenance {
    use super::*;
    #[test]
    fn prune() {
        let p = Profile::new();
        let h = p.host();
        let v = post(&h, PRUNE, Value::Null).unwrap();
        assert_eq!(
            v,
            json!({"name":"checkpoints-prune","argv":["checkpoints","prune"]})
        );
        assert_eq!(p.started.get(), Some(Maintenance::Prune))
    }
    #[test]
    fn doctor() {
        let p = Profile::new();
        let h = p.host();
        let v = post(&h, "ops/doctor", Value::Null).unwrap();
        assert_eq!(v["name"], "doctor");
        assert_eq!(v["argv"], json!(["doctor"]))
    }
    #[test]
    fn audit() {
        let p = Profile::new();
        let h = p.host();
        let v = post(&h, "ops/security-audit", Value::Null).unwrap();
        assert_eq!(v["name"], "security-audit");
        assert_eq!(v["argv"], json!(["security", "audit"]))
    }
    #[test]
    fn busy() {
        let p = Profile::new();
        let h = p.host();
        p.busy.set(true);
        assert_eq!(post(&h, PRUNE, Value::Null), Err(409))
    }
    #[test]
    fn denied() {
        let p = Profile::new();
        let h = p.host();
        let mut h = h;
        h.allow_actions = false;
        for path in [PRUNE, "ops/doctor", "ops/security-audit"] {
            assert_eq!(post(&h, path, Value::Null), Err(403))
        }
        assert!(p.started.get().is_none())
    }
    #[test]
    fn ambiguous() {
        let p = Profile::new();
        let h = p.host();
        let q = Profile::new();
        let mut h = h;
        h.profiles.insert("q".into(), &q);
        assert_eq!(post(&h, PRUNE, Value::Null), Err(400))
    }
    #[test]
    fn scoped() {
        let p = Profile::new();
        let h = p.host();
        let q = Profile::new();
        let mut h = h;
        h.profiles.insert("q".into(), &q);
        post(&h, "ops/checkpoints/prune?profile=q", Value::Null).unwrap();
        assert_eq!(q.started.get(), Some(Maintenance::Prune));
        assert!(p.started.get().is_none())
    }
    #[test]
    fn injection() {
        let p = Profile::new();
        let h = p.host();
        let v = post(&h, "ops/doctor?argv=extra", Value::Null);
        if let Ok(v) = v {
            assert_eq!(v["argv"], json!(["doctor"]))
        } else {
            assert!(p.started.get().is_none())
        }
    }
}

mod logs {
    use super::*;
    #[test]
    fn complete() {
        let l = Log::default();
        let v = get(&logs(&l), LOG).unwrap();
        assert_eq!(
            v,
            json!({"pid":42,"lines":["first","second","last"],"name":"doctor","running":false,"exit_code":0})
        )
    }
    #[test]
    fn running() {
        let l = Log::default();
        let l = Log { running: true, ..l };
        let v = get(&logs(&l), LOG).unwrap();
        assert!(v["exit_code"].is_null());
        assert_eq!(v["running"], true)
    }
    #[test]
    fn exit() {
        let l = Log::default();
        let l = Log { exit: Some(2), ..l };
        assert_eq!(get(&logs(&l), LOG).unwrap()["exit_code"], 2)
    }
    #[test]
    fn unknown_exit() {
        let l = Log::default();
        let l = Log { exit: None, ..l };
        assert!(get(&logs(&l), LOG).unwrap()["exit_code"].is_null())
    }
    #[test]
    fn missing() {
        let l = Log::default();
        let l = Log { missing: true, ..l };
        assert_eq!(get(&logs(&l), LOG).unwrap()["lines"], json!([]))
    }
    #[test]
    fn denied() {
        let l = Log::default();
        let l = Log { denied: true, ..l };
        assert_eq!(get(&logs(&l), LOG), Err(403))
    }
    #[test]
    fn unknown() {
        let l = Log::default();
        assert_eq!(get(&logs(&l), "actions/not-registered/status"), Err(404))
    }
    #[test]
    fn filter() {
        let l = Log::default();
        assert_eq!(
            get(&logs(&l), "actions/doctor/status?lines=2").unwrap()["lines"],
            json!(["second", "last"])
        )
    }
    #[test]
    fn lower() {
        let l = Log::default();
        assert_eq!(
            get(&logs(&l), "actions/doctor/status?lines=0").unwrap()["lines"],
            json!(["last"])
        )
    }
    #[test]
    fn upper() {
        let l = Log::default();
        let l = Log {
            text: "one\n".repeat(2100),
            ..l
        };
        assert_eq!(
            get(&logs(&l), "actions/doctor/status?lines=5000").unwrap()["lines"]
                .as_array()
                .unwrap()
                .len(),
            2000
        )
    }
    #[test]
    fn default_count() {
        let l = Log::default();
        let l = Log {
            text: "one\n".repeat(205),
            ..l
        };
        assert_eq!(
            get(&logs(&l), LOG).unwrap()["lines"]
                .as_array()
                .unwrap()
                .len(),
            200
        )
    }
    #[test]
    fn invalid() {
        let l = Log::default();
        assert_eq!(get(&logs(&l), "actions/doctor/status?lines=x"), Err(422))
    }
    #[test]
    fn profile() {
        let l = Log::default();
        assert_eq!(
            get(&logs(&l), "actions/doctor/status?profile=else"),
            Err(404)
        )
    }
    #[test]
    fn cross() {
        let l = Log::default();
        assert_eq!(
            request(
                &logs(&l),
                "GET",
                "actions/doctor/status?profile=else",
                Some("home"),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn tool() {
        let l = Log::default();
        assert_eq!(
            get(&logs(&l), "actions/tools-post-setup/status").unwrap()["name"],
            "tools-post-setup"
        )
    }
    #[test]
    fn grant() {
        let l = Log::default();
        assert_eq!(
            get(&logs(&l), "actions/computer-use-grant/status").unwrap()["name"],
            "computer-use-grant"
        )
    }
}

#[cfg(unix)]
mod links {
    use super::*;
    #[test]
    fn folder() {
        let p = Profile::new();
        let h = p.host();
        use std::os::unix::fs::symlink;
        p.write("real/USER.md", "keep");
        symlink(p.home.join("real"), p.home.join("memories")).unwrap();
        assert_eq!(get(&h, MEMORY_API), Err(403));
        assert_eq!(post(&h, RESET, json!({})), Err(403));
        assert!(p.home.join("real/USER.md").is_file())
    }
    #[test]
    fn file() {
        let p = Profile::new();
        let h = p.host();
        use std::os::unix::fs::symlink;
        p.write("memories/MEMORY.md", "keep");
        symlink(
            p.home.join("memories/MEMORY.md"),
            p.home.join("memories/USER.md"),
        )
        .unwrap();
        assert_eq!(post(&h, RESET, json!({})), Err(403));
        assert!(p.home.join("memories/MEMORY.md").is_file())
    }
    #[test]
    fn checkpoint() {
        let p = Profile::new();
        let h = p.host();
        use std::os::unix::fs::symlink;
        p.write("real/hidden", "keep");
        symlink(p.home.join("real"), p.home.join("checkpoints")).unwrap();
        assert_eq!(get(&h, CHECK), Err(403))
    }
    #[test]
    fn nested() {
        let p = Profile::new();
        let h = p.host();
        use std::os::unix::fs::symlink;
        p.write("checkpoints/s/file", "x");
        symlink(
            p.home.join("checkpoints/s"),
            p.home.join("checkpoints/s/loop"),
        )
        .unwrap();
        assert_eq!(get(&h, CHECK).unwrap()["total_bytes"], 1)
    }
}
