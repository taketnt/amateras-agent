use super::{client::*, fixture::*};
pub use amateras_agent::{
    gateway::session_mutations::{import_sessions, ImportOwner},
    persistence::{
        authority::runtime::{
            parse_mutation, HistoryActor, HistoryWrite, ImportControl, MutationOutcome,
        },
        sqlite::authority::_binding_history::{history_binding, BINDING_PREFIX},
    },
    tui_gateway::method_ctx::WithImports,
};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicUsize, Ordering},
};
pub struct Projects;
impl RuntimeOwnership for Projects {
    fn assert_profile_owner(&self) -> Result<(), PersistenceError> {
        Ok(())
    }
    fn same_history_owner(&self, a: &str, b: &str, _: Option<&OwnerRule>) -> bool {
        a == b
    }
    fn active_import_project(&self, profile: &str, p: &str) -> bool {
        profile == "work" && p == "active"
    }
}
pub fn open() -> (Connection, SQLiteSessionRuntimeRepository) {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let uri = format!(
        "file:batch{}?mode=memory&cache=shared",
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let db = Connection::open(&uri).unwrap();
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,revision INTEGER NOT NULL,phase TEXT NOT NULL,row_count INTEGER NOT NULL,todos TEXT NOT NULL,updated_at INTEGER,archived INTEGER NOT NULL DEFAULT 0,pinned INTEGER NOT NULL DEFAULT 0);
 CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id),seq INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(session_id,seq));
 CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);").unwrap();
    ensure_binding_schema(&db).unwrap();
    ensure_runtime_schema(&db).unwrap();
    db.execute("INSERT INTO runtime_epoch VALUES(1,4,'inst')", [])
        .unwrap();
    let writer = Connection::open(uri).unwrap();
    writer.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    (
        db,
        SQLiteSessionRuntimeRepository::new(writer, Box::new(Projects)).unwrap(),
    )
}
pub struct Receiver {
    pub checks: RefCell<Vec<Vec<String>>>,
    pub deny: Option<usize>,
    pub events: Vec<Value>,
    pub rule: OwnerRule,
}
impl Default for Receiver {
    fn default() -> Self {
        Self {
            checks: RefCell::default(),
            deny: None,
            events: vec![],
            rule: OwnerRule {
                host_subject: "owner".into(),
                login_providers: Default::default(),
                messaging_labels: Default::default(),
            },
        }
    }
}
impl Handler for Receiver {
    fn owns(&self, _: &AuthorityConnection, _: &str) -> bool {
        false
    }
    fn call(&mut self, _: &AuthorityConnection, _: &str, _: &Value) -> ControlResult {
        Err(AuthorityRefusal::new("fallback"))
    }
}
impl ImportOwner for Receiver {
    fn authorize_import(&self, a: &AuthorityConnection, ids: &[String]) -> ControlResult<()> {
        assert_eq!(a.profile(), "work");
        let mut checks = self.checks.borrow_mut();
        checks.push(ids.to_vec());
        if self.deny == Some(checks.len()) {
            Err(AuthorityRefusal::new("permission_denied"))
        } else {
            Ok(())
        }
    }
    fn import_owner_rule(&self) -> &OwnerRule {
        &self.rule
    }
    fn import_committed(&mut self, out: &MutationOutcome) {
        assert!(!out.replayed && out.gone.is_none());
        self.events.push(Value::Object(out.result.clone()))
    }
}
pub fn request(sid: &str, rows: Value) -> Value {
    json!({"session_id":sid,"operation":"import","request_id":"bring","expected_revision":0,"payload":{"sessions":rows}})
}
pub fn send(repo: &dyn SessionRuntimeRepository, h: &mut Receiver, p: &Value) -> ControlResult {
    import_sessions(repo, 4, "work", &actor(&["read", "create"]), p, h)
}
pub fn get(db: &Connection, id: &str, field: &str) -> Option<String> {
    db.query_row(
        &format!("SELECT CAST({field} AS TEXT) FROM sessions WHERE id=?"),
        [id],
        |r| r.get(0),
    )
    .unwrap()
}
pub fn count(db: &Connection, table: &str) -> usize {
    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}
pub fn empty(db: &Connection) {
    for t in ["sessions", "messages", "state_meta"] {
        assert_eq!(count(db, t), 0, "{t}")
    }
}
