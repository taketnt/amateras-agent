use super::fixture::*;
pub use amateras_agent::persistence::{
    authority::vocabulary::admission_fingerprint,
    sqlite::{
        authority::_runtime_retirement::{delete_stored_session, retired_session},
        conversation::_store::{
            retirement::{retire_mutation_receipts, retire_routes, RETIRED_PREFIX},
            terminal::*,
        },
    },
};
use rusqlite::OptionalExtension;
pub fn remove(
    db: &mut Connection,
    id: &str,
    pinned: bool,
    shared: bool,
) -> Result<Value, PersistenceError> {
    let tx = db.transaction().unwrap();
    let result = delete_stored_session(&tx, id, pinned, &|_, _| shared, None)?;
    tx.commit().unwrap();
    Ok(result)
}
pub fn meta(db: &Connection, key: &str) -> Option<Value> {
    db.query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .unwrap()
    .map(|raw| serde_json::from_str(&raw).unwrap())
}
pub fn put(db: &Connection, key: &str, value: Value) {
    db.execute(
        "INSERT INTO state_meta(key,value) VALUES(?,?)",
        params![key, value.to_string()],
    )
    .unwrap();
}
pub fn worker(db: &Connection, sid: &str, state: &str) {
    db.execute("INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest,last_sequence) VALUES('job',?,'compute',4,0,?,'digest',2)",params![sid,state]).unwrap();
    for (seq, op, body) in [
        (1, "session.read", json!({"messages":["private"]})),
        (2, "execution.finish", json!({"closed":true})),
    ] {
        let digest = admission_fingerprint(sid, &json!({"operation":op,"payload":{}}));
        db.execute(
            "INSERT INTO worker_receipts VALUES('job',?,?,?)",
            params![seq, digest, body.to_string()],
        )
        .unwrap();
    }
    put(db, "worker-annotations:job:1:1", json!({"private":true}));
}
pub fn terminal(db: &Connection, sid: &str) {
    db.execute("INSERT INTO session_admissions(admission_id,request_id,principal_id,target_session_id,lineage_json,payload_json,payload_digest,intent,status,owner_epoch,generation,outcome)
 VALUES('ad','req','owner',?,'[\"private\"]','{\"text\":\"private\"}','keep','queue','terminal',4,0,'completed')",[sid]).unwrap();
    put(
        db,
        &format!("{RESULT_PREFIX}ad"),
        json!({"result":{"messages":["private"],"last_reasoning":"private","tools":["private"],"_turn_user_row":"private","final_response":"kept","usage":5}}),
    );
}
