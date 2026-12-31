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

#[cfg(test)]
mod validation_approval {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    struct Script(VecDeque<Value>);
    impl Provider for Script {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            self.0
                .pop_front()
                .ok_or_else(|| "unexpected provider request".into())
        }
    }
    fn task(name: &str, args: Value) -> Value {
        json!({"type":"function","id":"task","function":{"name":name,"arguments":args}})
    }
    fn write(name: &str) -> Value {
        task(name, json!({"todos":[{"id":"1","content":"one"}]}))
    }
    fn batch(mut calls: Vec<Value>) -> Value {
        for (i, c) in calls.iter_mut().enumerate() {
            c["id"] = json!(format!("task-{i}"));
        }
        json!({"role":"assistant","tool_calls":calls})
    }
    fn finish(a: &mut Agent, mut steps: Vec<Value>) {
        steps.push(json!({"role":"assistant","content":"done"}));
        let budget = steps.len();
        let mut p = Script(steps.into());
        assert_eq!(a.turn("go", &mut p, budget).unwrap(), "done");
    }
    fn prompt_agent(choice: Choice) -> (Agent, Arc<Mutex<Vec<Value>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let mut agent = Agent::default();
        agent.approvals = Gate::new(ask(), move |name, args, persistent| {
            assert_eq!(name, "todo_list");
            assert!(!persistent);
            record.lock().unwrap().push(args.clone());
            choice
        });
        (agent, seen)
    }
    mod provider_authorization {
        use super::*;
        use amateras_agent::agent::{
            interrupt_control::InterruptControl, turn_api_error::Attempt,
            turn_recovery::RetryPatch, turn_truncation::RetryOptions,
        };
        struct Structured(VecDeque<Value>);
        impl Provider for Structured {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                panic!("single shot")
            }
            fn attempt_for_turn(
                &mut self,
                h: &[Value],
                _: &InterruptControl,
                _: RetryOptions,
                patch: &RetryPatch,
            ) -> Result<Attempt, String> {
                let mut request = json!({"messages":h,"max_tokens":4096});
                patch.apply(&mut request);
                Attempt::from_response(
                    self.0.pop_front().expect("unexpected retry"),
                    &request,
                    &Value::Null,
                )
            }
            fn wait_for_provider_retry(&mut self, _: std::time::Duration, _: &InterruptControl) {}
        }
        fn attempt_before_call() -> Vec<Value> {
            vec![
                json!({"status_code":503}),
                json!({"status_code":429}),
                json!({"status_code":402,"message":"can only afford 1,024 tokens"}),
                json!({"status_code":400,"message":"max_tokens is limited to 1024"}),
                json!({"choices":[]}),
            ]
        }
        fn done() -> Value {
            json!({"role":"assistant","content":"done"})
        }
        #[test]
        fn retry_does_not_authorize_tool() {
            for failure in attempt_before_call() {
                let (mut a, seen) = prompt_agent(Choice::Deny);
                let mut script =
                    Structured([failure, batch(vec![write("TodoList")]), done()].into());
                a.turn("go", &mut script, 3).unwrap();
                assert_eq!(seen.lock().unwrap().len(), 1);
                assert_eq!(a.todos.snapshot()["revision"], 0);
                assert_eq!(a.tool_tally.refused, 1);
            }
        }
        #[test]
        fn retry_after_grant_does_not_request_or_reuse_grant() {
            for failure in attempt_before_call() {
                let (mut a, seen) = prompt_agent(Choice::Once);
                let mut script = Structured([batch(vec![write("todo")]), failure, done()].into());
                a.turn("go", &mut script, 3).unwrap();
                assert_eq!(seen.lock().unwrap().len(), 1);
                assert_eq!(a.todos.snapshot()["revision"], 1);
                assert_eq!(a.turn_summary.tally.total_tools(), 1);
            }
        }
        #[test]
        fn embedded_failure_does_not_ask_or_dispatch() {
            for mut call in [
                batch(vec![write("todo")]),
                batch(vec![write("todo"), write("todo_list")]),
            ] {
                call["error"] = json!({"status_code":503,"retry_after":1});
                let (mut a, seen) = prompt_agent(Choice::Once);
                let mut script = Structured([call].into());
                assert!(a.turn("go", &mut script, 4).is_err());
                assert!(seen.lock().unwrap().is_empty());
                assert_eq!(a.todos.snapshot()["revision"], 0);
            }
        }
        #[test]
        fn fresh_call_requires_fresh_choice() {
            let (mut a, seen) = prompt_agent(Choice::Once);
            let call = batch(vec![write("todo")]);
            let mut script =
                Structured([call.clone(), json!({"status_code":503}), call, done()].into());
            assert_eq!(a.turn("go", &mut script, 4).unwrap(), "done");
            assert_eq!(seen.lock().unwrap().len(), 2);
            assert_eq!(a.turn_summary.tally.total_tools(), 2);
        }
    }
    #[test]
    fn every_repaired_spelling_obeys_canonical_deny() {
        for name in [
            "TODO",
            "todo-list",
            "TodoList",
            "todo list",
            "TodoTool_tool",
            "todo_list\" attr",
        ] {
            let mut a = Agent::default();
            a.approvals.policy = Policy::parse(&json!({"todo_list":"deny"})).unwrap();
            finish(&mut a, vec![batch(vec![write(name)])]);
            assert_eq!(a.todos.snapshot()["revision"], 0, "{name}");
            assert_eq!(a.tool_tally.refused, 1);
            assert_eq!(a.turn_summary.tally.total_tools(), 0);
        }
    }
    #[test]
    fn final_dictionary_is_what_approval_sees() {
        let (mut a, seen) = prompt_agent(Choice::Once);
        let args = json!({"merge":true,"todos":[{"id":"1","content":"one"}]});
        finish(&mut a, vec![batch(vec![task("TodoList", args.clone())])]);
        assert_eq!(*seen.lock().unwrap(), vec![args]);
        assert_eq!(a.todos.snapshot()["revision"], 1);
    }
    #[test]
    fn nested_deny_is_evaluated_after_normalization() {
        let mut a = Agent::default();
        a.approvals.policy = Policy::parse(&json!({"todo_list(todos=one)":"deny"})).unwrap();
        finish(&mut a, vec![batch(vec![write("todo-list")])]);
        assert_eq!(a.tool_tally.refused, 1);
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn empty_args_are_presented_as_an_object() {
        let (mut a, seen) = prompt_agent(Choice::Deny);
        finish(&mut a, vec![batch(vec![task("todo", json!(" "))])]);
        assert_eq!(*seen.lock().unwrap(), vec![json!({})]);
        assert!(!a.tool_tally.may_have_run());
    }
    #[test]
    fn invalid_name_never_prompts() {
        let (mut a, seen) = prompt_agent(Choice::Once);
        finish(&mut a, vec![batch(vec![write("todo_lists"), write("")])]);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn unknown_sibling_does_not_bypass_local_prompt() {
        let (mut a, seen) = prompt_agent(Choice::Deny);
        finish(&mut a, vec![batch(vec![write("external"), write("todo")])]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(a.tool_tally.refused, 1);
        assert_eq!(a.tool_tally.not_started, 1);
        assert!(!a.tool_tally.may_have_run());
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn feedback_for_bad_sibling_has_no_authorization() {
        let (mut a, seen) = prompt_agent(Choice::Once);
        let invalid = batch(vec![write("todo_list"), task("todo", json!("[]"))]);
        finish(&mut a, vec![invalid; 3]);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(a.todos.snapshot()["revision"], 0);
        assert_eq!(a.tool_tally.not_started, 2);
    }
    #[test]
    fn only_corrected_response_consumes_one_time_choice() {
        let (mut a, seen) = prompt_agent(Choice::Once);
        let invalid = batch(vec![write("todo"), task("todo", json!("{bad}"))]);
        let mut steps = vec![invalid; 3];
        steps.push(batch(vec![write("TodoList")]));
        finish(&mut a, steps);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(a.todos.snapshot()["revision"], 1);
        assert_eq!(a.turn_summary.tally.total_tools(), 1);
    }
    #[test]
    fn salvaged_read_still_needs_permission() {
        let (mut a, seen) = prompt_agent(Choice::Deny);
        finish(
            &mut a,
            vec![batch(vec![
                task("todo", json!("{bad}")),
                task("todo", json!("{}")),
            ])],
        );
        assert_eq!(*seen.lock().unwrap(), vec![json!({})]);
        assert_eq!(a.tool_tally.refused, 1);
        assert_eq!(a.turn_summary.tally.total_tools(), 0);
    }
    #[test]
    fn truncated_sibling_never_prompts_for_earlier_write() {
        let (mut a, seen) = prompt_agent(Choice::Once);
        let calls = batch(vec![write("todo"), task("todo", json!("{"))]);
        assert!(a.turn("go", &mut Script([calls].into()), 1).is_err());
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(a.todos.snapshot()["revision"], 0);
    }
    #[test]
    fn repaired_name_shares_grant_only_for_identical_arguments() {
        let (mut a, seen) = prompt_agent(Choice::Session);
        finish(&mut a, vec![batch(vec![write("TodoList")])]);
        finish(&mut a, vec![batch(vec![write("todo")])]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        finish(
            &mut a,
            vec![batch(vec![task("todo_list", json!({"todos":[]}))])],
        );
        assert_eq!(seen.lock().unwrap().len(), 2);
    }
    #[test]
    fn changed_policy_overrides_earlier_repaired_grant() {
        let (mut a, seen) = prompt_agent(Choice::Session);
        finish(&mut a, vec![batch(vec![write("todo")])]);
        a.approvals.policy = Policy::parse(&json!({"todo_list":"deny"})).unwrap();
        finish(&mut a, vec![batch(vec![write("TodoList")])]);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(a.tool_tally.refused, 1);
        assert_eq!(a.todos.snapshot()["revision"], 1);
    }
}
