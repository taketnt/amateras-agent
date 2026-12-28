use amateras_agent::{
    approval::{
        gate::{Choice, Gate},
        tool_policy::{Decision, Policy},
    },
    tools::calls::handle_function_call,
    Agent, Provider,
};
use rusqlite::Connection;
use serde_json::{json, Value};

fn ask() -> Policy {
    Policy::parse(&json!({"todo_list":"ask"})).unwrap()
}

#[test]
fn strictest_rule_and_nested_scope() {
    let p = Policy::parse(
        &json!({"mcp_mail_*":"ask","mcp_mail_send":"allow","mcp_mail_send(to=private*)":"deny"}),
    )
    .unwrap();
    assert_eq!(
        p.evaluate(
            "mcp_mail_send",
            &json!({"to":["public",{"mail":"PRIVATE@example.test"}]})
        ),
        Decision::Deny
    );
    assert_eq!(
        p.evaluate("mcp_mail_send", &json!({"to":"public"})),
        Decision::Ask
    );
    assert_eq!(p.evaluate("other", &json!({})), Decision::Allow);
    for v in [
        json!(null),
        json!({"":"ask"}),
        json!({"bad":"yes"}),
        json!({"x(y)":"deny"}),
        json!({"a*b":"deny"}),
    ] {
        assert!(Policy::parse(&v).is_err())
    }
}

#[test]
fn once_is_not_remembered_and_session_matches_exact_args() {
    let mut answers = [Choice::Once, Choice::Session, Choice::Deny, Choice::Deny].into_iter();
    let mut gate = Gate::new(ask(), move |name, _, persistent| {
        assert!(!persistent);
        assert_eq!(name, "todo_list");
        answers.next().unwrap()
    });
    let a = json!({"merge":true,"todos":[]});
    for _ in 0..3 {
        gate.authorize("todo", &a).unwrap();
    }
    assert!(gate
        .authorize("todo_list", &json!({"merge":false,"todos":[]}))
        .is_err());
    gate.revoke("todo", &a).unwrap();
    assert!(gate.authorize("todo", &a).is_err());
}

#[test]
fn unavailable_prompt_or_storage_cannot_authorize() {
    let mut gate = Gate::default();
    gate.policy = ask();
    assert!(gate.authorize("todo", &json!({})).is_err());
    let mut gate = Gate::new(ask(), |_, _, _| Choice::Always);
    assert!(gate.authorize("todo", &json!({})).is_err());
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE tool_grants(wrong TEXT)")
        .unwrap();
    let mut gate = Gate::new(ask(), |_, _, _| panic!())
        .with_storage(db, "t", "u", "c")
        .unwrap();
    assert!(gate.authorize("todo", &json!({})).is_err());
}

#[test]
fn reopen_scope_deny_and_revocation() {
    let dir = std::env::temp_dir().join(format!("aa-grants-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("grants.db");
    let open = |t, u, c, answer| {
        Gate::new(ask(), move |_, _, enabled| {
            assert!(enabled);
            answer
        })
        .with_storage(Connection::open(&file).unwrap(), t, u, c)
        .unwrap()
    };
    let a = json!({"todos":[{"content":"sensitive-marker","id":"10"}],"merge":true});
    let b: Value = serde_json::from_str(
        r#"{"merge":true,"todos":[{"id":"10","content":"sensitive-marker"}]}"#,
    )
    .unwrap();
    open("t", "u", "c", Choice::Always)
        .authorize("todo", &a)
        .unwrap();
    assert!(!std::fs::read(&file)
        .unwrap()
        .windows(16)
        .any(|x| x == b"sensitive-marker"));
    for (t, u, c) in [("x", "u", "c"), ("t", "x", "c"), ("t", "u", "x")] {
        assert!(open(t, u, c, Choice::Deny).authorize("todo", &a).is_err());
    }
    let mut g = open("t", "u", "c", Choice::Deny);
    g.authorize("todo_list", &b).unwrap();
    assert!(g.authorize("todo", &json!({})).is_err());
    g.policy = Policy::parse(&json!({"todo":"deny"})).unwrap();
    assert!(g.authorize("todo_list", &a).is_err());
    g.revoke("todo", &a).unwrap();
    drop(g);
    assert!(open("t", "u", "c", Choice::Deny)
        .authorize("todo", &a)
        .is_err());
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

struct Stub;
impl Provider for Stub {
    fn complete(&mut self, h: &[Value]) -> Result<Value, String> {
        if h.last().unwrap()["role"] == "tool" {
            return Ok(json!({"role":"assistant","content":"done"}));
        }
        Ok(
            json!({"role":"assistant","tool_calls":[{"type":"function","id":"a","function":{"name":"todo","arguments":json!({"todos":[{"content":"new","id":"42"}]}).to_string()}}]}),
        )
    }
}

#[test]
fn blocked_dispatch_never_changes_tasks() {
    let mut a = Agent::default();
    a.approvals.policy = Policy::parse(&json!({"todo_list":"deny"})).unwrap();
    a.turn("task", &mut Stub, 2).unwrap();
    assert_eq!(a.todos.snapshot()["revision"], 0);
    assert!(a.history()[2]["content"]
        .as_str()
        .unwrap()
        .contains("denied"));
    a.approvals = Gate::new(ask(), |_, _, _| Choice::Once);
    a.turn("retry", &mut Stub, 2).unwrap();
    assert_eq!(a.todos.snapshot()["revision"], 1);
    a.approvals.policy = Policy::parse(&json!({"todo_list(merge=true)":"deny"})).unwrap();
    let v = handle_function_call(
        &mut a,
        &json!({"name":"todo","arguments":"{\"merge\":true,\"todos\":[]}"}),
    );
    assert!(v["error"].is_string());
}
