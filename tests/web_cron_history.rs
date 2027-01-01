use amateras_agent::{
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::cron::{CronHistory, CronProfile},
        web_server_app::{App, Request},
    },
    persistence::sqlite::conversation::_store::sql_common,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn create() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,revision INTEGER DEFAULT 1,updated_at INTEGER,
        row_count INTEGER DEFAULT 1,archived INTEGER DEFAULT 0,pinned INTEGER DEFAULT 0,
        input_tokens INTEGER DEFAULT 2,output_tokens INTEGER DEFAULT 3,actual_cost_usd REAL,estimated_cost_usd REAL DEFAULT 0.25,project_id TEXT);
        CREATE TABLE messages(session_id TEXT,body TEXT);").unwrap();
    sql_common::ensure_store_schema(&db).unwrap();
    db
}
fn add(db: &Connection, id: &str, t: i64, source: &str) {
    db.execute(
        "INSERT INTO sessions(id,started_at,source,title,system_prompt) VALUES(?,?,?,?,'secret')",
        params![id, t, source, id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO messages VALUES(?,?)",
        params![
            id,
            json!({"role":"user","content":format!("prompt {id}")}).to_string()
        ],
    )
    .unwrap();
}
fn principal(profile: Option<&str>) -> Principal {
    Principal {
        user: "alice".into(),
        provider: "local".into(),
        profile: profile.map(str::to_owned),
        source: Source::Session,
        local_owner: false,
    }
}
use amateras_agent::cron::{executions::Ledger, jobs::CronStore};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
struct Root {
    home: PathBuf,
    store: CronStore,
}
impl Root {
    fn new(rows: Value) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let home = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tmp")
            .join(format!(
                "{}-{}-{}-{}",
                env!("CARGO_CRATE_NAME"),
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&home).unwrap();
        let store = CronStore::open(&home).unwrap();
        let r = Self { home, store };
        r.write(json!({"jobs":rows}).to_string());
        r
    }
    fn write(&self, data: String) {
        fs::write(self.home.join("cron/jobs.json"), data).unwrap()
    }
    fn doc(&self, name: &str, text: impl AsRef<[u8]>) {
        let dir = self.home.join("cron/output/a");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(name), text).unwrap()
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.home).unwrap()
    }
}
fn root() -> Root {
    Root::new(json!([{"id":"a","name":"Morning","enabled":true}]))
}
fn history<'a>(a: &'a Root, b: Option<&'a Root>) -> CronHistory<'a> {
    let mut profiles = BTreeMap::from([("default".into(), CronProfile::new(&a.store))]);
    if let Some(b) = b {
        profiles.insert("alpha".into(), CronProfile::new(&b.store));
    }
    CronHistory {
        profiles,
        now: 800.,
    }
}

fn call(h: &CronHistory<'_>, path: &str, p: Option<&Principal>) -> Result<Value, u16> {
    let origin = "https://app.example";
    App::new(origin, "", 65536, "webapp").unwrap().dispatch(
        Request {
            method: "GET",
            target: &format!("/api/cron/jobs{path}"),
            host: "app.example",
            origin: Some(origin),
            length: None,
            content_type: None,
            principal: p,
        },
        &[][..],
        h,
    )
}
fn get(h: &CronHistory<'_>, path: &str) -> Value {
    call(h, path, Some(&principal(None))).unwrap()
}
fn runs(r: &Root) -> Value {
    get(&history(r, None), "/a/runs")["runs"].take()
}
fn sessions(a: &Root, db: &Connection) -> Value {
    let mut h = history(a, None);
    h.profiles.get_mut("default").unwrap().sessions = Some(db);
    get(&h, "/a/runs")["runs"].take()
}
const OLD: &str = "cron_a_20240101_010203";
fn admit(db: &Connection, user: &str, req: &str) {
    db.execute_batch("CREATE TABLE IF NOT EXISTS session_admissions(seq INTEGER PRIMARY KEY,principal_id TEXT,target_session_id TEXT,request_id TEXT);CREATE TABLE IF NOT EXISTS state_meta(key TEXT PRIMARY KEY,value TEXT);").unwrap();
    db.execute("INSERT INTO session_admissions(principal_id,target_session_id,request_id) VALUES(?,'new',?)",params![user,req]).unwrap();
}

mod profiles {
    use super::*;
    #[test]
    fn list() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "").as_array().unwrap().len(), 2)
    }
    #[test]
    fn default_wins() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "?profile=all")[0]["name"], "Morning")
    }
    #[test]
    fn stamp() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/a")["is_default_profile"], true)
    }
    #[test]
    fn alpha() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/b")["profile"], "alpha")
    }
    #[test]
    fn hint() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/a?profile=alpha")["name"], "clone")
    }
    #[test]
    fn fallback() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/b?profile=default")["name"], "Alias")
    }
    #[test]
    fn by_name() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/aLiAs")["id"], "b")
    }
    #[test]
    fn none() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "?profile=missing"), json!([]))
    }
    #[test]
    fn unknown() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(call(&h, "/missing", Some(&principal(None))), Err(404))
    }
    #[test]
    fn duplicate() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        b.write(json!([{"id":"x","name":"N"},{"id":"y","name":"n"}]).to_string());
        assert_eq!(call(&h, "/n", Some(&principal(None))), Err(409))
    }
    #[test]
    fn id_first() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        b.write(json!([{"id":"x","name":"b"},{"id":"b","name":"real"}]).to_string());
        assert_eq!(get(&h, "/b")["name"], "real")
    }
    #[test]
    fn bad_store() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        b.write("{".into());
        assert_eq!(call(&h, "?profile=alpha", Some(&principal(None))), Err(503))
    }
    #[test]
    fn partial() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        b.write("{".into());
        assert_eq!(get(&h, "").as_array().unwrap().len(), 1)
    }
    #[test]
    fn unkeyed() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        b.write(json!([{},{"id":"unknown"}]).to_string());
        assert_eq!(get(&h, "").as_array().unwrap().len(), 3)
    }
    #[test]
    fn read_only() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        let data = json!([{"id":"b","repeat":{"completed":"2"}}]).to_string();
        b.write(data.clone());
        assert_eq!(get(&h, "/b")["repeat"]["completed"], 2);
        assert_eq!(
            fs::read_to_string(b.home.join("cron/jobs.json")).unwrap(),
            data
        )
    }
    #[test]
    fn private() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(
            call(&h, "/a", Some(&principal(Some("alpha")))).unwrap()["name"],
            "clone"
        )
    }
    #[test]
    fn restricted() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(
            call(&h, "", Some(&principal(Some("default"))))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        )
    }
    #[test]
    fn no_escape() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(
            call(&h, "/b/runs", Some(&principal(Some("default")))),
            Err(404)
        )
    }
    #[test]
    fn anonymous() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(call(&h, "", None), Err(401))
    }
    #[test]
    fn foreign_0() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(
            call(&h, "?profile=all", Some(&principal(Some("default")))),
            Err(403)
        )
    }
    #[test]
    fn foreign_1() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(
            call(&h, "/a?profile=alpha", Some(&principal(Some("default")))),
            Err(403)
        )
    }
    #[test]
    fn foreign_2() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(
            call(
                &h,
                "/a/runs?profile=alpha",
                Some(&principal(Some("default")))
            ),
            Err(403)
        )
    }
    #[test]
    fn limit_0() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/a/runs")["limit"], 20)
    }
    #[test]
    fn limit_1() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/a/runs?limit=0")["limit"], 1)
    }
    #[test]
    fn limit_2() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/a/runs?limit=1000")["limit"], 100)
    }
    #[test]
    fn limit_3() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/a/runs?limit=3")["limit"], 3)
    }
    #[test]
    fn limit_4() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        assert_eq!(get(&h, "/a/runs?limit=-7")["limit"], 1)
    }
    #[test]
    fn clock() {
        let a = root();
        let b = Root::new(json!([{"id":"a","name":"clone"},{"id":"b","name":"Alias"}]));
        let h = history(&a, Some(&b));
        let mut h = h;
        h.now = f64::NAN;
        assert_eq!(call(&h, "/a/runs", Some(&principal(None))), Err(503))
    }
}

mod documents {
    use super::*;
    #[test]
    fn empty() {
        let a = root();
        assert_eq!(runs(&a), json!([]))
    }
    #[test]
    fn markdown() {
        let a = root();
        a.doc("a.md", "hello");
        assert_eq!(runs(&a)[0]["preview"], "hello")
    }
    #[test]
    fn extension() {
        let a = root();
        a.doc("a.txt", "secret");
        assert_eq!(runs(&a), json!([]))
    }
    #[test]
    fn bom() {
        let a = root();
        a.doc("a.md", "\u{feff} 一\n二");
        assert_eq!(runs(&a)[0]["title"], "一 二")
    }
    #[test]
    fn utf8() {
        let a = root();
        a.doc("a.md", [255]);
        assert_eq!(runs(&a)[0]["preview"], "�")
    }
    #[test]
    fn blank() {
        let a = root();
        a.doc("a.md", "  ");
        assert_eq!(runs(&a)[0]["title"], "Script-only run")
    }
    #[test]
    fn cap() {
        let a = root();
        a.doc("a.md", " ".repeat(65536) + "secret");
        assert!(runs(&a)[0]["preview"].is_null())
    }
    #[test]
    fn native() {
        let a = root();
        a.store.save_job_output("a", "saved", 2).unwrap();
        assert_eq!(runs(&a)[0]["title"], "saved")
    }
    #[test]
    fn foreign() {
        let a = root();
        a.store.save_job_output("b", "hidden", 2).unwrap();
        assert_eq!(runs(&a), json!([]))
    }
    #[test]
    fn utc() {
        let a = root();
        a.doc("2024-01-01_00-00-00.md", "utc");
        assert_eq!(runs(&a)[0]["started_at"], 1704067200.)
    }
    #[test]
    fn sorted() {
        let a = root();
        a.doc("2024-01-01_00-00-00.md", "first");
        a.doc("2024-01-02_00-00-00.md", "second");
        assert_eq!(
            get(&history(&a, None), "/a/runs?limit=1")["runs"][0]["title"],
            "second"
        )
    }
    #[test]
    fn fallback() {
        let a = root();
        a.write(
            json!([{"id":"a","last_run_at":12,"last_status":"timed_out","last_error":"oops"}])
                .to_string(),
        );
        assert_eq!(runs(&a)[0]["title"], "TIMED OUT · oops")
    }
    #[test]
    fn missing_date() {
        let a = root();
        a.write(json!([{"id":"a","last_status":"failed"}]).to_string());
        assert_eq!(runs(&a), json!([]))
    }
    #[test]
    fn symlink() {
        let a = root();
        a.doc("secret.txt", "private");
        let d = a.home.join("cron/output/a");
        #[cfg(unix)]
        std::os::unix::fs::symlink(d.join("secret.txt"), d.join("x.md")).unwrap();
        assert_eq!(runs(&a), json!([]))
    }
    #[test]
    fn directory() {
        let a = root();
        fs::create_dir_all(a.home.join("cron/output/a/b.md")).unwrap();
        assert_eq!(runs(&a), json!([]))
    }
}

mod conversation {
    use super::*;
    #[test]
    fn old() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        assert_eq!(sessions(&a, &db)[0]["id"], OLD)
    }
    #[test]
    fn status() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        assert_eq!(sessions(&a, &db)[0]["is_active"], true)
    }
    #[test]
    fn private() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        assert!(!sessions(&a, &db).to_string().contains("secret"))
    }
    #[test]
    fn archived() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET archived=1").unwrap();
        assert_eq!(sessions(&a, &db)[0]["archived"], true)
    }
    #[test]
    fn ended() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET ended_at=710")
            .unwrap();
        assert_eq!(sessions(&a, &db)[0]["is_active"], false)
    }
    #[test]
    fn exclude_0() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET hidden=1").unwrap();
        assert_eq!(sessions(&a, &db), json!([]))
    }
    #[test]
    fn exclude_1() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET archived=2").unwrap();
        assert_eq!(sessions(&a, &db), json!([]))
    }
    #[test]
    fn exclude_2() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET profile_name='other'")
            .unwrap();
        assert_eq!(sessions(&a, &db), json!([]))
    }
    #[test]
    fn exclude_3() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET source='cli'")
            .unwrap();
        assert_eq!(sessions(&a, &db), json!([]))
    }
    #[test]
    fn exclude_4() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET id='cron_ab_20240101_010203'")
            .unwrap();
        assert_eq!(sessions(&a, &db), json!([]))
    }
    #[test]
    fn exclude_5() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET id='cron_a_b_20240101_010203'")
            .unwrap();
        assert_eq!(sessions(&a, &db), json!([]))
    }
    #[test]
    fn exclude_6() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        db.execute_batch("UPDATE sessions SET id='cron_a_bad'")
            .unwrap();
        assert_eq!(sessions(&a, &db), json!([]))
    }
    #[test]
    fn unified() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        add(&db, "new", 790, "cron");
        admit(&db, "cron-owner", "cron:a:exec");
        assert_eq!(sessions(&a, &db)[0]["cron_execution_id"], "exec")
    }
    #[test]
    fn wrong_owner() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        add(&db, "new", 790, "cron");
        admit(&db, "other", "cron:a:exec");
        assert_eq!(sessions(&a, &db)[0]["id"], OLD)
    }
    #[test]
    fn wrong_job() {
        let a = root();
        let db = create();
        add(&db, OLD, 700, "cron");
        add(&db, "new", 790, "cron");
        admit(&db, "cron-owner", "cron:another:exec");
        assert_eq!(sessions(&a, &db)[0]["id"], OLD)
    }
}

mod ledger {
    use super::*;
    #[test]
    fn completed() {
        let a = root();
        let mut l = Ledger::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let e = l.create_execution("a", "manual", None).unwrap();
        l.finish_execution(&e.id, true, None, None, false).unwrap();
        let mut h = history(&a, None);
        let db = create();
        add(&db, "new", 790, "cron");
        admit(&db, "cron-owner", &format!("cron:a:{}", e.id));
        let profile = h.profiles.get_mut("default").unwrap();
        profile.sessions = Some(&db);
        profile.executions = Some(&l);
        assert_eq!(
            get(&h, "/a/runs")["runs"][0]["execution_outcome"]["status"],
            "completed"
        )
    }
    #[test]
    fn failed() {
        let a = root();
        let mut l = Ledger::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let e = l.create_execution("a", "manual", None).unwrap();
        l.finish_execution(&e.id, false, None, None, false).unwrap();
        let mut h = history(&a, None);
        let db = create();
        add(&db, "new", 790, "cron");
        admit(&db, "cron-owner", &format!("cron:a:{}", e.id));
        let profile = h.profiles.get_mut("default").unwrap();
        profile.sessions = Some(&db);
        profile.executions = Some(&l);
        assert_eq!(
            get(&h, "/a/runs")["runs"][0]["execution_outcome"]["status"],
            "failed"
        )
    }
    #[test]
    fn cancelled() {
        let a = root();
        let mut l = Ledger::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let e = l.create_execution("a", "manual", None).unwrap();
        l.finish_execution(&e.id, false, None, None, true).unwrap();
        let mut h = history(&a, None);
        let db = create();
        add(&db, "new", 790, "cron");
        admit(&db, "cron-owner", &format!("cron:a:{}", e.id));
        let profile = h.profiles.get_mut("default").unwrap();
        profile.sessions = Some(&db);
        profile.executions = Some(&l);
        assert_eq!(
            get(&h, "/a/runs")["runs"][0]["execution_outcome"]["status"],
            "cancelled"
        )
    }
}
