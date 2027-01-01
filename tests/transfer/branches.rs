pub use amateras_agent::persistence::{
    authority::bindings::local_session_id,
    core::errors::PersistenceError,
    sqlite::{
        authority::{
            _mutation::mutate_runtime_session, bindings::ensure_binding_schema,
            runtime::ensure_runtime_schema,
        },
        conversation::_store::local::POLICY_PREFIX,
    },
};
pub use rusqlite::{params, Connection};
pub use serde_json::{json, Value};

pub fn root() -> String {
    local_session_id("work", "owner", "original").0
}
pub fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;
 CREATE TABLE sessions(id TEXT PRIMARY KEY,revision INTEGER NOT NULL,phase TEXT NOT NULL,row_count INTEGER NOT NULL,todos TEXT NOT NULL,updated_at INTEGER,archived INTEGER NOT NULL DEFAULT 0,pinned INTEGER NOT NULL DEFAULT 0);
 CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id),seq INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(session_id,seq));
 CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);").unwrap();
    ensure_binding_schema(&db).unwrap();
    ensure_runtime_schema(&db).unwrap();
    db.execute("INSERT INTO runtime_epoch VALUES(1,4,'inst')", [])
        .unwrap();
    let id = root();
    db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,title,system_prompt_hash) VALUES(?,0,'new',0,'{}','acp','親','hash')",[&id]).unwrap();
    let receipt = json!({"profile_id":"work","principal_id":"owner","request_id":"original","session_id":id,"route":format!("local:work:{id}"),
 "entry":{"session_id":id,"origin":{"profile":"work","chat_id":id}},
 "policy":{"source":"acp","request_json":"{}","model":"demo","cwd":null,"edit_approval_policy":"auto","toolsets":["base"]},"picks":["workspace","reasoning"]});
    db.execute(
        "INSERT INTO state_meta VALUES(?,?)",
        params![format!("{POLICY_PREFIX}{id}"), receipt.to_string()],
    )
    .unwrap();
    db
}
pub fn append(db: &Connection, sid: &str, v: Value) -> i64 {
    db.execute("INSERT INTO messages(session_id,seq,body) SELECT ?1,count(*),?2 FROM messages WHERE session_id=?1",params![sid,v.to_string()]).unwrap();
    db.last_insert_rowid()
}
pub fn admit(db: &Connection, sid: &str, status: &str, mark: Option<i64>) {
    db.execute("INSERT INTO session_admissions(admission_id,request_id,principal_id,target_session_id,lineage_json,payload_json,payload_digest,intent,status,owner_epoch,generation,transcript_mark)
 VALUES(lower(hex(randomblob(8))),lower(hex(randomblob(8))),'owner',?1,'[]','{}','hash','queue',?2,4,0,?3)",params![sid,status,mark]).unwrap();
}
pub fn rows(db: &Connection, sid: &str) -> Vec<Value> {
    let mut stmt = db
        .prepare("SELECT body FROM messages WHERE session_id=? ORDER BY seq")
        .unwrap();
    let data = stmt.query_map([sid], |r| r.get::<_, String>(0)).unwrap();
    data.map(|s| serde_json::from_str(&s.unwrap()).unwrap())
        .collect()
}
pub fn fork(db: &mut Connection, through: Option<i64>) -> Result<Vec<Value>, PersistenceError> {
    let mut payload = json!({});
    if let Some(id) = through {
        payload["through_message_id"] = id.into()
    }
    let before = rows(db, &root());
    let res = mutate_runtime_session(
        db,
        4,
        "owner",
        &root(),
        "fork",
        0,
        &json!({"operation":"branch","payload":payload}),
        Some(0),
    )?;
    let child = res["result"]["branched_session_id"].as_str().unwrap();
    let history = rows(db, child);
    assert_eq!(res["result"]["copied_messages"], history.len());
    assert_eq!(rows(db, &root()), before);
    Ok(history)
}
