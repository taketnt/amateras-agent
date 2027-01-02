use super::{client::*, fixture::*};
pub use amateras_agent::tui_gateway::methods_subagents::*;
use std::cell::Cell;
pub const ROUTE: &str = "agent:work:chat:dm:room";
pub const METHOD: &str = "subagent.roster";
pub struct Access {
    pub denied: Vec<String>,
    pub checks: Cell<usize>,
    pub revoke_at: usize,
}
impl Handler for Access {
    fn owns(&self, _: &AuthorityConnection, s: &str) -> bool {
        let n = self.checks.get() + 1;
        self.checks.set(n);
        n < self.revoke_at && !self.denied.iter().any(|v| v == s)
    }
    fn call(&mut self, _: &AuthorityConnection, _: &str, _: &Value) -> ControlResult {
        panic!("generic request")
    }
}
pub struct Source {
    pub current: Scope,
    pub db: Connection,
    pub missing: bool,
    pub records: Vec<Value>,
    pub processes: Vec<(String, u64, String, String)>,
    pub prepared: Option<LiveWork>,
    pub captures: usize,
    pub reads: Cell<usize>,
    pub checks: Cell<usize>,
    pub replace_at: usize,
    pub fail: bool,
}
impl RosterSource for Source {
    fn scope(&self) -> ControlResult<Scope> {
        let n = self.checks.get() + 1;
        self.checks.set(n);
        let mut stamp = self.current.clone();
        if n >= self.replace_at {
            stamp.generation += 1;
        }
        Ok(stamp)
    }
    fn capture(&mut self) -> ControlResult<LiveWork> {
        self.captures += 1;
        if self.fail {
            return Err(AuthorityRefusal::new("storage_unavailable"));
        }
        let mut work = self.prepared.take().unwrap_or_default();
        for row in &self.records {
            work.child(row)?;
        }
        for (id, generation, parent, route) in &self.processes {
            work.process(id, *generation, parent, route)?;
        }
        Ok(work)
    }
    fn database(&self) -> ControlResult<Option<&Connection>> {
        self.reads.set(self.reads.get() + 1);
        Ok((!self.missing).then_some(&self.db))
    }
}
pub struct Panel {
    pub access: Access,
    pub source: Source,
}
pub fn setup() -> Panel {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,source TEXT NOT NULL DEFAULT 'chat',profile_name TEXT DEFAULT 'work',session_key TEXT,row_count INTEGER DEFAULT 0,model_config TEXT,ended_at REAL,end_reason TEXT,started_at REAL DEFAULT 1,last_activity_at REAL,handoff_state TEXT,user_id TEXT,chat_id TEXT,chat_type TEXT,thread_id TEXT);
 CREATE TABLE messages(session_id TEXT);").unwrap();
    let panel = Panel {
        access: Access {
            denied: vec![],
            checks: Cell::new(0),
            revoke_at: usize::MAX,
        },
        source: Source {
            current: Scope {
                profile: "work".into(),
                subject: "owner".into(),
                home: "store".into(),
                generation: 1,
                sole: false,
            },
            db,
            missing: false,
            records: vec![],
            processes: vec![],
            prepared: None,
            captures: 0,
            reads: Cell::new(0),
            checks: Cell::new(0),
            replace_at: usize::MAX,
            fail: false,
        },
    };
    panel.insert(&root(), ROUTE, 1);
    panel
}
pub fn task(name: &str) -> Value {
    json!({"subagent_id":name,"owner_profile_home":"store","owner_agent_session_id":root(),"depth":0,"status":"running","started_at":4,"goal_preview":"短い説明","goal":"private goal","agent":{"token":"private token"},"owner_transport":"private transport"})
}
impl Panel {
    pub fn insert(&self, id: &str, key: &str, time: i64) {
        self.source
            .db
            .execute(
                "INSERT INTO sessions(id,session_key,started_at) VALUES(?,?,?)",
                params![id, key, time],
            )
            .unwrap();
    }
    pub fn sql(&self, sql: &str) {
        self.source.db.execute_batch(sql).unwrap();
    }
    pub fn job(&mut self, parent: &str, route: &str) {
        let id = format!("job-{}", self.source.processes.len());
        self.source
            .processes
            .push((id, 1, parent.into(), route.into()));
    }
    pub fn mount(&mut self) -> WithRoster<'_, Access, Source> {
        WithRoster {
            host: &mut self.access,
            source: &mut self.source,
        }
    }
    pub fn send(&mut self, p: Value) -> Value {
        rpc(&mut link(), &mut self.mount(), METHOD, p)
    }
    pub fn sessions(&mut self) -> Value {
        let v = self.send(json!({}));
        assert!(v["result"]["sessions"].is_array(), "{v}");
        v["result"]["sessions"].clone()
    }
    pub fn empty(&mut self) {
        assert_eq!(self.sessions(), json!([]));
    }
    pub fn only(&mut self) -> Value {
        let rows = self.sessions();
        assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
        rows[0].clone()
    }
    pub fn failure(&mut self, reason: &str) {
        let v = self.send(json!({}));
        assert_eq!(v["error"]["message"], reason, "{v}");
        assert!(v.get("result").is_none());
    }
}
