use super::fixture::*;
pub use amateras_agent::persistence::sqlite::conversation::_store::sql_common::conversation_generation;
pub fn route() -> String {
    format!("local:work:{}", root())
}
pub fn saved(db: &Connection) -> Value {
    let raw: String = db
        .query_row(
            "SELECT value FROM state_meta WHERE key=?",
            [format!("{POLICY_PREFIX}{}", root())],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}
pub fn save(db: &Connection, v: &Value) {
    db.execute(
        "UPDATE state_meta SET value=? WHERE key=?",
        params![v.to_string(), format!("{POLICY_PREFIX}{}", root())],
    )
    .unwrap();
    db.execute("INSERT OR REPLACE INTO gateway_routing(scope,session_key,entry_json,updated_at) VALUES('',?,?,1)",params![route(),v["entry"].to_string()]).unwrap();
}
pub fn routed(db: &Connection) -> Value {
    let raw: String = db
        .query_row(
            "SELECT entry_json FROM gateway_routing WHERE scope='' AND session_key=?",
            [route()],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}
pub fn ready() -> Connection {
    let db = database();
    let mut v = saved(&db);
    let origin = json!({"platform":"local","profile":"work","chat_id":root(),"user_id":"owner"});
    v["entry"] = json!({"session_id":root(),"session_key":route(),"platform":"local","origin":origin,"chat_type":"dm","display_name":"client","created_at":"old","input_tokens":700,"message_count":12,"compression_count":2,"transient":"discard"});
    v["policy"]["model"] = json!("chosen");
    v["policy"]["cwd"] = json!("new-dir");
    v["extension"] = json!({"keep":true});
    save(&db, &v);
    db.execute("UPDATE sessions SET session_key=?1,chat_id=?2,user_id='owner',profile_name='work',source='local',created_source='gui',chat_type='dm',origin_json=?3,thread_id='thread',display_name='client',model='old',cwd='old-dir',
 tool_names='tools',git_branch='topic',git_repo_root='repo',pinned=1,hidden=1,project_id='proj',turn_started_at=9,model_config=json_object('_voice_chat',1),row_count=1",params![route(),root(),origin.to_string()]).unwrap();
    append(&db, &root(), json!({"role":"user","content":"old prompt"}));
    db
}
pub fn issue(db: &mut Connection, n: i64) -> Result<Value, PersistenceError> {
    mutate_runtime_session(
        db,
        4,
        "owner",
        &root(),
        &format!("reset-{n}"),
        n,
        &json!({"operation":"reset","payload":{}}),
        Some(n),
    )
}
pub fn count(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}
pub fn unchanged(db: &Connection, original: &Value) {
    assert_eq!(saved(db), *original);
    assert_eq!(count(db, "SELECT count(*) FROM sessions"), 1);
    assert_eq!(
        count(
            db,
            "SELECT runtime_revision+runtime_generation+(ended_at IS NOT NULL) FROM sessions"
        ),
        0
    );
    assert_eq!(
        count(db, "SELECT count(*) FROM conversation_generations"),
        0
    );
    assert_eq!(count(db, "SELECT count(*) FROM messages"), 1);
    assert_eq!(count(db,"SELECT count(*) FROM state_meta WHERE key NOT LIKE 'gateway.local_policy.v1:%' AND key NOT LIKE 'gateway.detached_worker%'"),0);
}
pub fn compress(db: &Connection, tip: &str) {
    let mut v = saved(db);
    let parent = v["entry"]["session_id"].as_str().unwrap().to_owned();
    db.execute(
        "UPDATE sessions SET end_reason='compression',ended_at=2 WHERE id=?",
        [&parent],
    )
    .unwrap();
    db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,session_key,chat_id,user_id,profile_name,parent_session_id,model,created_source)
 SELECT ?,0,'new',0,'{}',source,session_key,chat_id,user_id,profile_name,id,model,created_source FROM sessions WHERE id=?",params![tip,parent]).unwrap();
    if v["lineage"].is_null() {
        v["lineage"] = json!([root()])
    }
    v["lineage"].as_array_mut().unwrap().push(json!(tip));
    v["entry"]["session_id"] = json!(tip);
    save(db, &v);
}
