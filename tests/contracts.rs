use amateras_agent::{session::*, todo::TodoStore, Agent, Provider};
use serde_json::{json, Value};
use std::collections::VecDeque;

#[test]
fn namespaces() {
    for (key, g, s) in [
        ("agent:main:dm", Some("default"), Some("default")),
        ("agent:main~:dm", Some("main"), Some("main")),
        ("agent::dm", Some("default"), None),
        ("agent:team", Some("team"), None),
        ("room:team:x", None, None),
    ] {
        assert_eq!(
            (profile_from_session_key(key), session_key_profile(key)),
            (g, s)
        )
    }
}
#[test]
fn rollback_and_noop() {
    let mut t = TodoStore::default();
    let write = json!({"todos":[{"id":"1","content":"go"}]});
    let first = t.call(&write).unwrap();
    assert_eq!(first["revision"], 1);
    assert_eq!(first, t.call(&write).unwrap());
    assert!(t
        .call(&json!({"merge":true,"todos":[{"id":"1","status":"completed"},{"id":"2"}]}))
        .is_err());
    assert_eq!(first, t.call(&json!({})).unwrap());
    let r = t
        .call(&json!({"merge":true,"todos":[{"id":"1","status":"COMPLETED"}]}))
        .unwrap();
    assert_eq!(r["summary"]["completed"], 1);
    assert_eq!(r["revision"], 2);
}
#[test]
fn priority_and_last_duplicate() {
    let r=TodoStore::default().call(&json!({"todos":[{"id":"a","content":"first"},{"id":"a","content":"last"},{"id":"b","content":"work","status":"in_progress"}]})).unwrap();
    assert_eq!(r["todos"][0]["id"], "b");
    assert_eq!(r["todos"][1]["content"], "last");
    assert_eq!(r["summary"]["total"], 2);
}
#[test]
fn limits() {
    let mut a: Vec<_> = (0..260)
        .map(|n| json!({"id":n.to_string(),"content":"x"}))
        .collect();
    a[0]["content"] = json!("あ".repeat(4001));
    let r = TodoStore::default().call(&json!({"todos":a})).unwrap();
    assert_eq!(
        r["todos"][0]["content"].as_str().unwrap().chars().count(),
        4000
    );
    assert_eq!(r["not_saved"]["count"], 4);
    assert_eq!(r["summary"]["total"], 256);
}
#[test]
fn cycles() {
    let r=TodoStore::default().call(&json!({"todos":[{"id":"a","content":"a","parent":"b"},{"id":"b","content":"b","parent":"a"},{"id":"c","content":"c","parent":"z"}]})).unwrap();
    assert!(r["todos"][0].get("parent").is_none());
    assert_eq!(r["todos"][1]["parent"], "a");
    assert!(r["todos"][2].get("parent").is_none());
}
struct Mock(VecDeque<Value>);
impl Provider for Mock {
    fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
        self.0.pop_front().ok_or("empty".into())
    }
}
fn call(id: &str, name: &str, args: &str) -> Value {
    json!({"id":id,"type":"function","function":{"name":name,"arguments":args}})
}
fn reply(calls: Vec<Value>) -> Value {
    json!({"role":"assistant","tool_calls":calls})
}
#[test]
fn tool_sequence() {
    let mut a = Agent::default();
    let mut p = Mock(
        [
            reply(vec![
                call(
                    "a",
                    "todo_list",
                    r#"{"todos":[{"id":"1","content":"work"}]}"#,
                ),
                call("b", "todo_list", "{}"),
            ]),
            json!({"role":"assistant","content":"ok"}),
        ]
        .into(),
    );
    assert_eq!(a.turn("start", &mut p, 2).unwrap(), "ok");
    let h = a.history();
    assert_eq!(h[2]["tool_call_id"], "a");
    assert_eq!(h[3]["tool_call_id"], "b");
    assert_eq!(h[2]["content"], h[3]["content"]);
    assert_eq!(
        serde_json::from_str::<Value>(h[3]["content"].as_str().unwrap()).unwrap()["revision"],
        1
    );
}
#[test]
fn reject_batch_before_mutation() {
    let mut a = Agent::default();
    let c = call("a", "todo_list", r#"{"todos":[{"content":"x"}]}"#);
    assert!(a
        .turn("start", &mut Mock([reply(vec![c.clone(), c])].into()), 1)
        .is_err());
    assert_eq!(a.todos.call(&json!({})).unwrap()["revision"], 0);
}
#[test]
fn bounded_unknown_and_invalid() {
    let mut a = Agent::default();
    // Unclosed arguments stop the whole batch before any call runs.
    let r = reply(vec![call("a", "shell", "{}"), call("b", "todo_list", "{")]);
    assert_eq!(
        a.turn("start", &mut Mock([r].into()), 1).unwrap_err(),
        "truncated tool call arguments"
    );
    assert_eq!(a.history().len(), 1);
    assert_eq!(a.todos.snapshot()["revision"], 0);
}

#[test]
fn replacement_policy_is_selected_at_compile_time() {
    let mut store = TodoStore::default();
    let before = store
        .call(&json!({"todos":[{"id":"x","content":"original"}]}))
        .unwrap();
    let result = store.call(&json!({"todos":[null,{"id":"x","content":"new"},42]}));
    if cfg!(feature = "extended") {
        assert_eq!(result.unwrap_err(), "expected todo object");
        assert_eq!(store.call(&json!({})).unwrap(), before);
    } else {
        let after = result.unwrap();
        let placeholder = json!({"id":"?","content":"(invalid item)","status":"pending"});
        assert_eq!(
            after["todos"],
            json!([placeholder,{"id":"x","content":"new","status":"pending"},placeholder])
        );
    }
    assert!(store.call(&json!({"merge":true,"todos":[null]})).is_err());
}

#[test]
fn prefers_call_id_and_accepts_legacy_todo() {
    let mut agent = Agent::default();
    let mut c = call(
        "item",
        "todo",
        r#"{"todos":[{"id":"one","content":"work"}]}"#,
    );
    c["call_id"] = json!("primary");
    let mut p = Mock([reply(vec![c]), json!({"role":"assistant","content":"done"})].into());
    assert_eq!(agent.turn("start", &mut p, 2).unwrap(), "done");
    assert_eq!(agent.history()[2]["tool_call_id"], "primary");
    assert_eq!(agent.todos.call(&json!({})).unwrap()["revision"], 1);
}
