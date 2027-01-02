use super::{
    client::{link, rpc, AuthorityConnection, ControlResult, Host},
    editor,
    fixture::{json, params, Value},
};
pub use amateras_agent::{
    persistence::sqlite::conversation::{
        _store::sql_common::ensure_store_schema, sessions::roster,
    },
    tui_gateway::{
        methods_profiles::{RosterDetails, RosterHost, RosterScope, WithRoster},
        profile_roster_cache::{Reader, RosterCache},
    },
};
pub use rusqlite::Connection;
pub use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
pub const LIST: &str = "profiles.list";
pub struct Directory {
    pub scope: RosterScope,
    pub calls: Cell<usize>,
    pub parses: Cell<usize>,
    pub revoke: bool,
    pub bot: String,
}
impl RosterHost for Directory {
    fn roster_scope(&self, _: &AuthorityConnection) -> ControlResult<RosterScope> {
        let mut scope = self.scope.clone();
        if self.revoke && self.calls.get() > 0 {
            scope.generation += 1;
        }
        self.calls.set(self.calls.get() + 1);
        Ok(scope)
    }
    fn decode_profile(&self, text: &str) -> Option<Value> {
        self.parses.set(self.parses.get() + 1);
        serde_json::from_str(text).ok()
    }
    fn launch_details(&self, _: &RosterScope) -> RosterDetails {
        RosterDetails {
            model: Some("example".into()),
            provider: Some("anthropic".into()),
            skill_count: 8,
            bot_title: self.bot.clone(),
        }
    }
}
pub struct Panel {
    pub app: editor::App,
    pub owner: Directory,
    pub cache: RosterCache,
}
pub fn setup() -> Panel {
    let app = editor::setup();
    let scope = RosterScope {
        subject: "owner".into(),
        profile: "work".into(),
        root: app.dir.clone(),
        generation: 1,
        discover: false,
        routes: Default::default(),
        machine_name: "Mac".into(),
        install_id: "install".into(),
        bot_mode_protocol: true,
    };
    let a = Panel {
        app,
        owner: Directory {
            scope,
            calls: Cell::new(0),
            parses: Cell::new(0),
            revoke: false,
            bot: String::new(),
        },
        cache: RosterCache::default(),
    };
    a.add("work", json!({}));
    a
}
impl Panel {
    pub fn add(&self, name: &str, doc: Value) -> PathBuf {
        let home = self.app.dir.join("profiles").join(name);
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("profile.yaml"), doc.to_string()).unwrap();
        home
    }
    pub fn home(&self) -> PathBuf {
        self.app.dir.join("profiles/work")
    }
    pub fn mount(&mut self) -> WithRoster<'_, Host, Directory> {
        WithRoster {
            host: &mut self.app.host,
            owner: &self.owner,
            cache: &mut self.cache,
        }
    }
    pub fn send(&mut self, p: Value) -> Value {
        rpc(&mut link(), &mut self.mount(), LIST, p)
    }
    pub fn rows(&mut self) -> Value {
        let r = self.send(json!({}));
        assert!(r["result"]["profiles"].is_array(), "{r}");
        r["result"]["profiles"].clone()
    }
    pub fn names(&mut self) -> Vec<String> {
        self.rows()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap().into())
            .collect()
    }
}
pub fn db_at(home: &Path) -> Connection {
    let db = Connection::open(home.join("state.db")).unwrap();
    db.execute_batch("PRAGMA application_id=0x414d4154;
 CREATE TABLE sessions(id TEXT PRIMARY KEY,archived INTEGER DEFAULT 0,row_count INTEGER DEFAULT 0,updated_at INTEGER);
 CREATE TABLE messages(session_id TEXT,seq INTEGER,body TEXT,PRIMARY KEY(session_id,seq));
 CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT);").unwrap();
    ensure_store_schema(&db).unwrap();
    db
}
pub fn session(db: &Connection, id: &str, user: &str, source: &str, stamp: f64) {
    db.execute("INSERT INTO sessions(id,user_id,source,started_at,last_activity_at,chat_id,title) VALUES(?1,?2,?3,1,?4,'local-'||?1,?1)",params![id,user,source,stamp]).unwrap();
}
pub fn age(path: &Path) {
    fs::File::open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(60))
        .unwrap();
}
pub fn reader() -> Reader {
    Reader {
        profile: "work".into(),
        generation: 1,
        subject: "owner".into(),
        operator: false,
    }
}
