pub use amateras_agent::{
    approval::gate::Choice,
    gateway::{
        session_clarify_batch::Batch,
        session_contract::AuthorityRefusal,
        session_controls::{AuthorityConnection, ControlResult},
        session_pending_controls::{PendingControls, Response},
        session_server_requests::{Scope, ServerRequests},
    },
    tui_gateway::method_ctx::Clarifications,
};
pub use serde_json::{json, Value};
pub fn controls() -> PendingControls {
    PendingControls::new("s", 3).unwrap()
}
pub fn approve(t: &mut PendingControls, v: Value) -> ControlResult {
    let mut data = json!({"request_id":"a","command":"run"});
    data.as_object_mut()
        .unwrap()
        .extend(v.as_object().unwrap().clone());
    t.register(&data, Some(10.0), 10.0, Value::clone)
}
pub fn card(t: &mut PendingControls) -> Value {
    approve(t, json!({})).unwrap()
}
pub fn jobs(t: &mut PendingControls) -> Value {
    approve(t,json!({"kind":"schedule","jobs":[{"index":1,"name":"one","summary":"first"},{"index":3,"name":"three","summary":"last"}]})).unwrap()
}
pub fn question(t: &mut PendingControls) -> Value {
    t.register_clarify(
        &json!({"clarify_id":"q","question":"which?","choices":["yes","no"]}),
        Some(15.0),
        10.0,
        str::to_owned,
    )
    .unwrap()
}
pub fn actor_with(caps: Value) -> AuthorityConnection {
    let mut a = AuthorityConnection::new(
        "work",
        "inst",
        &json!({"user_id":"user","capabilities":caps}),
        false,
    )
    .unwrap();
    if a.allows("session:read") {
        a.attach("s", 0, |_, _, _| true).unwrap();
    }
    a
}
pub fn actor() -> AuthorityConnection {
    actor_with(json!([
        "session:read",
        "session:approve",
        "session:respond"
    ]))
}
pub fn decision() -> Value {
    json!({"session_id":"s","execution_generation":3,"prompt_id":"a","choice":"once"})
}
pub fn reply() -> Value {
    json!({"session_id":"s","execution_generation":3,"prompt_id":"q","answer":"hello"})
}
pub fn scope() -> Scope {
    Scope {
        profile: "work".into(),
        session: "s".into(),
        stream_generation: 5,
    }
}
pub fn questions() -> Batch {
    Batch::new(&[
        json!({"qid":"one","question":"first","private":true}),
        json!({"qid":"two","question":"second","choices":["a","b"],"multi_select":true}),
    ])
    .unwrap()
}
pub fn lock() -> Value {
    json!({"request_id":"srq-a","question_id":"one","answer":"hello"})
}
pub fn answer() -> Value {
    json!({"jsonrpc":"2.0","id":"srq-a","result":{"answers":{"two":"b"},"outcome":"submitted"}})
}
pub fn decline(code: i64) -> Value {
    json!({"jsonrpc":"2.0","id":"srq-a","error":{"code":code}})
}
