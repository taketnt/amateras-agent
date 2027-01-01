use rusqlite::Connection;
use serde_json::{json, Value};

pub fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
 CREATE TABLE sessions(id TEXT PRIMARY KEY, parent_session_id TEXT, source TEXT, created_source TEXT, model_config TEXT, started_at REAL, ended_at REAL, end_reason TEXT, last_activity_at REAL, last_active REAL, updated_at REAL);
 CREATE TABLE messages(session_id TEXT,body TEXT);
 INSERT INTO sessions(id,source,started_at) VALUES('root','cli',1);").unwrap();
    db
}
pub fn put(db: &Connection, key: &str, v: Value) {
    db.execute(
        "INSERT OR REPLACE INTO state_meta VALUES (?,?)",
        [key, &v.to_string()],
    )
    .unwrap();
}
pub fn get(db: &Connection, key: &str) -> Value {
    let raw: String = db
        .query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
            r.get(0)
        })
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}
pub fn seed() -> Connection {
    let db = database();
    put(
        &db,
        "goal:root",
        json!({"goal":"修正","created_at":12.5,"status":"active","round":3,"turns_used":2,"max_turns":7,"subgoals":["A","B"],"evidence":{"A":["done","private"]},"custom":"retained","last_turn_at":15}),
    );
    put(
        &db,
        "loop:root",
        json!({"prompt":"点検","interval_seconds":60.0,"created_at":3,"next_due_at":4,"awaiting_response":true,"queued_turn":"old","route":{"chat_id":"private"},"ticks_fired":4,"custom":"retained"}),
    );
    put(
        &db,
        "heartbeat:root",
        json!({"prompt":"定期","interval_seconds":3600,"created_at":1,"last_fired_at":2,"fire_count":7,"custom":"retained"}),
    );
    db
}
