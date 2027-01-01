pub use amateras_agent::{
    gateway::{
        session_contract::AuthorityRefusal,
        session_controls::{AuthorityConnection, ControlResult},
        session_queued_controls::*,
    },
    persistence::{
        authority::admissions::*,
        sqlite::{
            authority::admissions::SQLiteAdmissionRepository,
            workers::executions::ensure_worker_schema,
        },
    },
};
use rusqlite::{params, Connection};
pub use serde_json::{json, Value};

pub fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
 CREATE TABLE sessions(id TEXT PRIMARY KEY,runtime_generation INTEGER NOT NULL DEFAULT 0,
 parent_session_id TEXT,end_reason TEXT,source TEXT DEFAULT 'cli',model_config TEXT DEFAULT '{}');
 INSERT INTO sessions(id) VALUES('s'),('other');",
    )
    .unwrap();
    ensure_worker_schema(&db).unwrap();
    db.execute("INSERT INTO runtime_epoch VALUES(1,4,'inst')", [])
        .unwrap();
    db
}
pub fn actor() -> AuthorityConnection {
    let mut c =
        AuthorityConnection::new("work", "inst", &json!({"user_id":"owner"}), false).unwrap();
    for sid in ["s", "other"] {
        c.attach(sid, 0, |_, _, _| true).unwrap();
    }
    c
}
pub fn queue<'a>(
    repo: &'a SQLiteAdmissionRepository<'a>,
) -> Queue<'a, SQLiteAdmissionRepository<'a>> {
    Queue {
        repo,
        epoch: 4,
        source: "tui",
        gate: AdmissionGate::Open,
        viewer_input: &|_| true,
    }
}
pub fn put(db: &Connection, id: &str, request: &str, sid: &str, owner: &str, payload: Value) {
    db.execute("INSERT INTO session_admissions(admission_id,request_id,principal_id,target_session_id,lineage_json,payload_json,payload_digest,intent,status,owner_epoch)
 VALUES(?,?,?,?,?,?,?,'queue','queued',4)",params![id,request,owner,sid,json!([sid]).to_string(),payload.to_string(),"initial"]).unwrap();
}
pub fn add(db: &Connection, id: &str, payload: Value) {
    put(db, id, &format!("input-{id}"), "s", "owner", payload)
}
pub fn original(db: &Connection) {
    add(db, "a", json!({"text":"first"}))
}
pub fn running(db: &Connection) {
    add(db, "live", json!({"text":"live"}));
    db.execute(
        "UPDATE session_admissions SET status='started',generation=3 WHERE admission_id='live'",
        [],
    )
    .unwrap();
}
pub fn target() -> Value {
    json!({"session_id":"s","admission_id":"a"})
}
pub fn edit() -> Value {
    json!({"session_id":"s","admission_id":"a","submission_id":"new","text":"edited"})
}
pub fn row(db: &Connection, id: &str) -> AdmissionRecord {
    SQLiteAdmissionRepository::new(db).get(id).unwrap().unwrap()
}
pub fn assert_queued(db: &Connection) {
    let r = row(db, "a");
    assert_eq!(r.status, AdmissionStatus::Queued);
    assert!(r.outcome.is_none());
}
pub fn reject<T>(r: ControlResult<T>, reason: &str) {
    let e = r.err().expect("expected refusal");
    assert_eq!(e.reason, reason)
}
pub fn quote() -> Value {
    json!({"author":"assistant","row_id":7,"excerpt":"answer"})
}
pub fn hold(db: &Connection) {
    SQLiteAdmissionRepository::new(db)
        .hold_queue(4, "s", &["input-a".into()])
        .unwrap();
}
pub fn stopped() -> GateRefusal {
    GateRefusal {
        reason: "runtime_draining".into(),
        field: None,
        detail: None,
    }
}
