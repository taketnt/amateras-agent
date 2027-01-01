use amateras_agent::{
    agent::{
        interrupt_control::InterruptControl, session_persistence::Session, turn_api_error::Attempt,
        turn_recovery::RetryPatch, turn_tool_round::RegisteredTools, turn_truncation::RetryOptions,
    },
    approval::{
        context::{ApprovalContext, ScopedGate},
        gate::{Choice, Gate},
        tool_policy::Policy,
    },
    tools::{
        registry::{Owner, ToolEntry, ToolRegistry},
        schemas::BuildOptions,
    },
    Agent, Provider,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};
fn cwd() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}
fn ctx() -> ApprovalContext {
    ApprovalContext {
        session_key: "s".into(),
        platform: "cli".into(),
        surface: "cli".into(),
        ..Default::default()
    }
}
fn gate(session: &str, policy: Value) -> ScopedGate {
    ScopedGate::new(session, &json!({"tools":policy}), |_, _, _| Choice::Deny).unwrap()
}
fn entry(name: &str, handler: impl Fn(&Value) -> String + Send + Sync + 'static) -> ToolEntry {
    ToolEntry::new(
        name,
        "web",
        json!({"description":"query", "parameters":{"type":"object","properties":{"q":{"type":"string"}},"required":["q"]}}),
        Owner::Builtin,
        handler,
    )
}
fn registry(entries: Vec<ToolEntry>) -> ToolRegistry {
    let mut r = ToolRegistry::default();
    for e in entries {
        r.register(None, e, false).unwrap()
    }
    r
}
fn bind(entries: Vec<ToolEntry>) -> RegisteredTools {
    RegisteredTools::new(
        registry(entries),
        ctx(),
        gate("s", json!({"web_search":"allow","web_extract":"allow"})),
        BuildOptions::default(),
        cwd(),
    )
    .unwrap()
}
fn echo() -> ToolEntry {
    entry("web_search", |v| json!({"reply":v["q"]}).to_string())
}
fn call(id: &str, name: &str) -> Value {
    json!({"type":"function","id":id,"function":{"name":name,"arguments":json!({"q":id}).to_string()}})
}
fn search() -> Value {
    call("first", "web_search")
}
#[derive(Default)]
struct Script {
    calls: Vec<Value>,
    defs: Vec<Option<Vec<Value>>>,
}
impl Script {
    fn new(calls: Vec<Value>) -> Self {
        Self {
            calls,
            ..Default::default()
        }
    }
}
impl Provider for Script {
    fn attempt_for_turn(
        &mut self,
        h: &[Value],
        control: &InterruptControl,
        retry: RetryOptions,
        p: &RetryPatch,
    ) -> Result<Attempt, String> {
        self.defs.push(p.tool_definitions().map(|v| v.to_vec()));
        self.complete_for_turn(h, control, retry)
            .map(Box::new)
            .map(Attempt::Reply)
    }
    fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
        if self.calls.is_empty() {
            Ok(json!({"role":"assistant","content":"done"}))
        } else {
            Ok(json!({"role":"assistant","tool_calls":std::mem::take(&mut self.calls)}))
        }
    }
}
fn agent(t: RegisteredTools) -> Agent {
    let mut a = Agent::default();
    a.set_registered_tools(Some(t));
    a
}
fn run(t: RegisteredTools, calls: Vec<Value>) -> Agent {
    let mut a = agent(t);
    assert_eq!(a.turn("go", &mut Script::new(calls), 2).unwrap(), "done");
    a
}
fn body(a: &Agent, i: usize) -> Value {
    let row = &a.history()[2 + i];
    assert_eq!(row["role"], "tool");
    serde_json::from_str(row["content"].as_str().unwrap()).unwrap()
}
#[test]
fn selection_reaches_each_request() {
    let mut a = agent(bind(vec![echo()]));
    let defs = a.registered_definitions().unwrap().to_vec();
    assert_eq!(defs[0]["function"]["name"], "web_search");
    let mut s = Script::new(vec![search()]);
    a.turn("go", &mut s, 2).unwrap();
    assert_eq!(s.defs, vec![Some(defs); 2]);
    assert_eq!(body(&a, 0)["reply"], "first");
    a.set_registered_tools(None);
    a.turn("next", &mut s, 1).unwrap();
    assert_eq!(s.defs.last(), Some(&None))
}
#[test]
fn mixed_slots_keep_ids() {
    let a = run(
        bind(vec![echo()]),
        vec![call("no", "todo_list"), search(), call("last", "other")],
    );
    for (i, id) in ["no", "first", "last"].into_iter().enumerate() {
        assert_eq!(a.history()[2 + i]["tool_call_id"], id)
    }
    assert_eq!(body(&a, 0)["executed"], false);
    assert_eq!(body(&a, 1)["reply"], "first");
    assert_eq!(body(&a, 2)["executed"], false)
}
#[test]
fn required_arg_checked() {
    let mut c = search();
    c["function"]["arguments"] = json!("{}");
    assert_eq!(
        body(&run(bind(vec![echo()]), vec![c]), 0)["executed"],
        false
    )
}
#[test]
fn no_implicit_approval() {
    let a = run(
        bind(vec![entry("other", |_| "{}".into())]),
        vec![call("x", "other")],
    );
    assert_eq!(body(&a, 0)["executed"], false)
}
#[test]
fn agent_denial_wins() {
    let mut a = agent(bind(vec![echo()]));
    a.approvals = Gate::new(
        Policy::parse(&json!({"web_search":"deny"})).unwrap(),
        |_, _, _| Choice::Deny,
    );
    a.turn("go", &mut Script::new(vec![search()]), 2).unwrap();
    assert_eq!(body(&a, 0)["executed"], false)
}
#[test]
fn wrong_gate() {
    assert!(RegisteredTools::new(
        registry(vec![echo()]),
        ctx(),
        gate("other", json!({"web_search":"allow"})),
        BuildOptions::default(),
        cwd()
    )
    .is_err())
}
#[test]
fn relative_workspace() {
    assert!(RegisteredTools::new(
        registry(vec![echo()]),
        ctx(),
        gate("s", json!({"web_search":"allow"})),
        BuildOptions::default(),
        Path::new(".")
    )
    .is_err())
}
#[test]
fn hosted_without_allowlist() {
    let t = RegisteredTools::new(
        registry(vec![echo()]),
        ctx(),
        gate("s", json!({"web_search":"allow"})),
        BuildOptions {
            hosted: true,
            ..Default::default()
        },
        cwd(),
    )
    .unwrap();
    assert!(t.definitions().is_empty());
    assert_eq!(body(&run(t, vec![search()]), 0)["executed"], false)
}
#[test]
fn missing_env() {
    let mut e = echo();
    e.requires_env.insert("KEY".into());
    assert!(bind(vec![e]).definitions().is_empty())
}
#[test]
fn unavailable() {
    let mut e = echo();
    e.check_fn = Some(Arc::new(|| false));
    assert!(bind(vec![e]).definitions().is_empty())
}
#[test]
fn other_session_hidden() {
    let mut r = ToolRegistry::default();
    r.register(Some("other"), echo(), false).unwrap();
    let t = RegisteredTools::new(
        r,
        ctx(),
        gate("s", json!({"web_search":"allow"})),
        BuildOptions::default(),
        cwd(),
    )
    .unwrap();
    assert!(t.definitions().is_empty())
}
#[test]
fn parallel_results_in_call_order() {
    let (tx, rx) = mpsc::channel();
    let rx = Mutex::new(rx);
    let t = bind(vec![
        entry("web_search", move |_| {
            json!({"received":rx.lock().unwrap().recv_timeout(Duration::from_secs(2)).is_ok()})
                .to_string()
        }),
        entry("web_extract", move |_| {
            let _ = tx.send(());
            json!({"second":true}).to_string()
        }),
    ])
    .with_parallel_tools(["web_search".into(), "web_extract".into()].into());
    let a = run(t, vec![search(), call("next", "web_extract")]);
    assert_eq!(body(&a, 0)["received"], true);
    assert_eq!(body(&a, 1)["second"], true)
}

#[test]
fn timeout_cancels_only_started() {
    let (tx, rx) = mpsc::channel();
    let rx = Mutex::new(rx);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let capture = seen.clone();
    let t = bind(vec![entry("web_search", move |_| {
        let _ = rx.lock().unwrap().recv_timeout(Duration::from_secs(3));
        "{}".into()
    })])
    .with_limits(&json!({"timeouts":{"tools":{"sequential_call":0.1}}}), None)
    .on_cancel(move |ids| {
        capture.lock().unwrap().extend_from_slice(ids);
        let _ = tx.send(());
    });
    let mut a = agent(t);
    assert!(a
        .turn(
            "go",
            &mut Script::new(vec![search(), call("later", "web_search")]),
            2
        )
        .is_err());
    assert_eq!(*seen.lock().unwrap(), ["first"]);
    assert_eq!(a.history()[2]["effect_disposition"], "unknown");
    assert_eq!(body(&a, 1)["executed"], false)
}
#[test]
fn panic_is_not_success() {
    let mut a = agent(bind(vec![entry("web_search", |_| panic!("worker"))]));
    assert!(a.turn("go", &mut Script::new(vec![search()]), 2).is_err());
    assert_eq!(a.history()[2]["effect_disposition"], "unknown")
}
struct Db(PathBuf);
impl Db {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = cwd().join("tmp").join(format!(
            "registered-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn path(&self) -> PathBuf {
        self.0.join("db")
    }
    fn open(&self, id: &str) -> Session {
        Session::open(&self.path(), id, true).unwrap()
    }
    fn slots(&self) -> Vec<(usize, String)> {
        let db = rusqlite::Connection::open(self.path()).unwrap();
        let mut q = db
            .prepare("SELECT slot, call_id FROM tool_dispatch_attempts ORDER BY slot")
            .unwrap();
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}
impl Drop for Db {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap()
    }
}
#[test]
fn wrong_durable_session() {
    let db = Db::new();
    let mut session = db.open("other");
    assert!(session
        .set_registered_tools(Some(bind(vec![echo()])))
        .is_err());
    assert!(session.agent().registered_definitions().is_none())
}
#[test]
fn resume_does_not_repeat() {
    let db = Db::new();
    let mut session = db.open("s");
    session
        .set_registered_tools(Some(bind(vec![echo()])))
        .unwrap();
    let mut script = Script::new(vec![
        call("hidden", "missing"),
        search(),
        call("third", "web_search"),
    ]);
    assert_eq!(
        session.turn("go", &mut script, 1).unwrap_err(),
        "step budget exhausted"
    );
    let expected = vec![(1, "first".into()), (2, "third".into())];
    assert_eq!(db.slots(), expected);
    drop(session);
    let mut reopened = db.open("s");
    assert_eq!(reopened.verdict().reason, "parallel_tool_round");
    assert_eq!(body(reopened.agent(), 2)["reply"], "third");
    assert!(reopened.resume(&mut script).is_err());
    assert_eq!(db.slots(), expected)
}
#[test]
fn durable_record_precedes_handler() {
    let db = Db::new();
    let path = db.path();
    let mut s = db.open("s");
    s.set_registered_tools(Some(bind(vec![entry("web_search", move |_| {
        let db = rusqlite::Connection::open(&path).unwrap();
        let id: String = db
            .query_row("SELECT call_id FROM tool_dispatch_attempts", [], |r| {
                r.get(0)
            })
            .unwrap();
        json!({"id":id}).to_string()
    })])))
    .unwrap();
    s.turn("go", &mut Script::new(vec![search()]), 2).unwrap();
    assert_eq!(body(s.agent(), 0)["id"], "first")
}

#[test]
fn extra_single_resume_only_answers() {
    let db = Db::new();
    let mut session = db.open("s");
    session
        .set_registered_tools(Some(bind(vec![echo()])))
        .unwrap();
    let mut script = Script::new(vec![search()]);
    assert_eq!(
        session.turn("go", &mut script, 1).unwrap_err(),
        "step budget exhausted"
    );
    drop(session);
    let mut reopened = db.open("s");
    assert!(reopened.verdict().eligible());
    assert_eq!(reopened.resume(&mut script).unwrap(), "done");
    assert_eq!(db.slots(), [(0, "first".into())]);
    assert!(reopened.resume(&mut script).is_err())
}
#[test]
fn extra_exact_names_only() {
    let a = run(
        bind(vec![echo()]),
        vec![call("wrong", "WEB_SEARCH"), search()],
    );
    assert_eq!(body(&a, 0)["executed"], false);
    assert_eq!(body(&a, 1)["reply"], "first")
}
#[test]
fn extra_mcp_excluded() {
    let mut e = echo();
    e.name = "mcp__srv__query".into();
    e.owner = Owner::Mcp {
        server: "srv".into(),
        tool: "query".into(),
    };
    assert!(bind(vec![e]).definitions().is_empty())
}
#[test]
fn extra_rechecks_availability() {
    let checks = Arc::new(AtomicUsize::new(0));
    let mut e = echo();
    let count = checks.clone();
    e.check_fn = Some(Arc::new(move || count.fetch_add(1, Ordering::Relaxed) == 0));
    let t = bind(vec![e]);
    assert_eq!(t.definitions().len(), 1);
    let a = run(t, vec![search()]);
    assert_eq!(body(&a, 0)["executed"], false);
    assert_eq!(checks.load(Ordering::Relaxed), 2)
}
#[test]
fn extra_rejected_cannot_use_deadline_hook() {
    let mut e = entry("__rejected", |_| "{}".into());
    let count = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    e.deadline_floor = Some(Arc::new(move |_| {
        c.fetch_add(1, Ordering::Relaxed);
        Duration::from_secs(1)
    }));
    let a = run(bind(vec![e]), vec![search()]);
    assert_eq!(body(&a, 0)["executed"], false);
    assert_eq!(count.load(Ordering::Relaxed), 0)
}

mod catalog_rejections {
    use super::*;
    fn message(t: RegisteredTools, name: &str) -> String {
        let r = body(&run(t, vec![call("id", name)]), 0);
        assert_eq!(r["executed"], false, "{r}");
        assert_eq!(r["error"], "tool not available");
        r["message"].as_str().unwrap().to_owned()
    }
    #[test]
    fn reordered_words_win_but_never_execute() {
        let t = bind(vec![
            entry("web_search", |_| panic!("guessed")),
            entry("search_webs", |_| panic!("guessed")),
        ]);
        let hint = message(t, "search_web");
        assert!(hint.contains("Did you mean `web_search`?"), "{hint}");
    }
    #[test]
    fn compound_name_and_spilled_attributes() {
        for name in [
            "WEB-SEARCH",
            "WEB SEARCH",
            "web_search\" data=private",
            "web_serch",
            "web_seach",
            "web_searches",
        ] {
            let hint = message(bind(vec![echo()]), name);
            assert!(hint.contains("Did you mean `web_search`?"), "{name} {hint}");
            assert!(!hint.contains("private"));
        }
    }
    #[test]
    fn hidden_exact_or_better_match_is_never_suggested() {
        for name in ["web_searche", "web_searches", "web-searche"] {
            let mut hidden = entry("web_searche", |_| panic!("hidden"));
            hidden.check_fn = Some(Arc::new(|| false));
            let hint = message(bind(vec![hidden, echo()]), name);
            assert!(!hint.contains("Did you mean"), "{hint}");
            assert!(!hint.contains("web_searche"));
            assert!(hint.contains("web_search"));
        }
    }
    #[test]
    fn equally_close_actions_do_not_pick_a_winner() {
        let v = message(
            bind(vec![
                entry("write_a", |_| panic!()),
                entry("write_b", |_| panic!()),
            ]),
            "write_c",
        );
        assert!(!v.contains("Did you mean"), "{v}");
        assert!(v.contains("write_a, write_b"), "{v}");
    }
    #[test]
    fn blank_and_untrusted_words_are_not_repeated() {
        let v = message(bind(vec![echo()]), " ");
        assert!(!v.contains("web_search"));
        assert!(v.contains("Empty tool name"));
        for name in ["unsafe\nweb_search", "xyz", "private-secret"] {
            let v = message(bind(vec![echo()]), name);
            assert!(!v.contains(name));
            assert!(!v.contains("Did you mean"));
        }
    }
    #[test]
    fn mixed_batch_preserves_order_and_results() {
        let a = run(
            bind(vec![echo()]),
            vec![
                call("one", "web_searc"),
                call("two", "web_search"),
                call("three", "search_web"),
            ],
        );
        for i in [0, 2] {
            let r = body(&a, i);
            assert_eq!(r["executed"], false);
            assert!(r["message"].as_str().unwrap().contains("Did you mean"));
        }
        assert_eq!(body(&a, 1)["reply"], "two");
    }
    #[test]
    fn hosted_selection_never_lists_omitted_tools() {
        let tools = RegisteredTools::new(
            registry(vec![echo()]),
            ctx(),
            gate("s", json!({})),
            BuildOptions {
                hosted: true,
                ..Default::default()
            },
            cwd(),
        )
        .unwrap();
        let v = message(tools, "web_serch");
        assert!(!v.contains("web_search"));
        assert!(!v.contains("Did you mean"));
    }
}

mod outbound_arguments {
    use super::*;
    use amateras_agent::agent::turn_request_assembly::assemble_api_request;
    fn rows(args: Value) -> Vec<Value> {
        vec![
            json!({"role":"user","content":"go"}),
            json!({"role":"assistant","content":"","tool_calls":[{"id":"a","type":"function","function":{"name":"web_search","arguments":args}}]}),
            json!({"role":"tool","tool_call_id":"a","content":"result"}),
        ]
    }
    fn projected(input: &[Value]) -> Vec<Value> {
        assemble_api_request(input,&[json!({"type":"function","function":{"name":"web_search","parameters":{"type":"object"}}})],&json!({})).api_messages
    }
    fn argument(row: &Value) -> &str {
        row["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .unwrap()
    }
    #[test]
    fn nested_keys_numbers_and_unicode() {
        let args = json!(" { \"z\": [ { \"y\": 2, \"a\": 1 }, 0.00001 ], \"a\": \"日本語🚀\" } ");
        let input = rows(args);
        let saved = input.clone();
        let expected = r#"{"a":"\u65e5\u672c\u8a9e\ud83d\ude80","z":[{"a":1,"y":2},1e-05]}"#;
        let first = projected(&input);
        assert_eq!(argument(&first[1]), expected);
        assert_eq!(argument(&projected(&first)[1]), expected);
        assert_eq!(input, saved);
    }
    #[test]
    fn structured_arguments_and_string_forms_agree() {
        let left = projected(&rows(json!({"z":null,"a":false,"list":["a",0]})));
        let right = projected(&rows(json!(r#"{ "z":null, "list": ["a", 0], "a":false}"#)));
        assert_eq!(argument(&left[1]), argument(&right[1]));
        assert_eq!(argument(&left[1]), r#"{"a":false,"list":["a",0],"z":null}"#);
    }
    #[test]
    fn identical_arguments_do_not_merge_calls_or_results() {
        let mut input = rows(json!(r#" { "b":2,"a":1 }"#));
        let mut next = input[1]["tool_calls"][0].clone();
        next["id"] = json!("b");
        input[1]["tool_calls"].as_array_mut().unwrap().push(next);
        input.push(json!({"role":"tool","tool_call_id":"b","content":"second"}));
        let r = projected(&input);
        let calls = &r[1]["tool_calls"];
        assert_eq!(calls[1]["function"]["arguments"], argument(&r[1]));
        assert_eq!(calls[1]["id"], "b");
        assert_eq!(r[2]["tool_call_id"], "a");
        assert_eq!(r[3]["tool_call_id"], "b");
    }
    #[test]
    fn malformed_history_keeps_corruption_notice() {
        let input = rows(json!("{bad"));
        let wire = projected(&input);
        assert_eq!(argument(&wire[1]), "{}");
        assert_ne!(wire[2]["content"], "result");
        assert_eq!(argument(&input[1]), "{bad");
        assert_eq!(input[2]["content"], "result");
    }
    #[test]
    fn controls_and_literal_backslashes_round_trip() {
        let v = json!({"key":"a\t\u{7f}\r\n\\u1234 \"é\""});
        let wire = projected(&rows(json!(v.to_string())));
        let encoded = argument(&wire[1]);
        assert!(encoded.bytes().all(|b| (32..127).contains(&b)));
        assert_eq!(serde_json::from_str::<Value>(encoded).unwrap(), v);
    }
}

mod expired_turn {
    use super::*;
    use amateras_agent::agent::{
        turn_response_check::REASONING_DEADLINE_EXCEEDED as END,
        turn_response_intake::DEADLINE_NOTICE,
    };
    struct Deadline {
        row: Value,
        calls: usize,
        warnings: Vec<String>,
    }
    impl Deadline {
        fn new(payload: Value) -> Self {
            let mut row = payload;
            row["role"] = json!("assistant");
            row["finish_reason"] = json!(END);
            Self {
                row,
                calls: 0,
                warnings: vec![],
            }
        }
    }
    impl Provider for Deadline {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            self.calls += 1;
            if self.calls > 1 {
                return Err("unexpected retry".into());
            }
            Ok(self.row.clone())
        }
        fn session_warning(&mut self, message: String) {
            self.warnings.push(message);
        }
    }
    #[test]
    fn expired_response_never_executes_or_retries() {
        let mut a = agent(bind(vec![entry("web_search", |_| panic!("expired"))]));
        let mut p = Deadline::new(
            json!({"content":"<think>private</think>続き","tool_calls":[search()],"usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}}),
        );
        assert_eq!(a.turn("go", &mut p, 8).unwrap_err(), END);
        assert_eq!(p.calls, 1);
        assert_eq!(p.warnings, [DEADLINE_NOTICE]);
        assert_eq!(a.usage.snapshot()["api_call_count"], 1);
        assert_eq!(a.history().len(), 2);
        assert_eq!(
            a.history()[1],
            json!({"role":"assistant","finish_reason":END,"content":"続き"})
        );
        assert!(a.retry_receipts().is_empty());
        assert_eq!(a.turn("next", &mut Script::default(), 2).unwrap(), "done");
    }
    #[test]
    fn empty_turn_does_not_invent_an_answer() {
        for v in [
            json!({}),
            json!({"content":"  "}),
            json!({"content":"<think>internal</think>"}),
            json!({"tool_calls":[search()]}),
            json!({"function_call":{"name":"web_search"}}),
        ] {
            let mut p = Deadline::new(v);
            let mut a = Agent::default();
            assert_eq!(a.turn("go", &mut p, 10).unwrap_err(), END);
            assert_eq!(a.history().len(), 1);
            assert_eq!(p.calls, 1);
        }
    }
    #[test]
    fn preserves_signed_records_without_tool_metadata() {
        let signed = json!({"type":"reasoning.text","text":"opaque","signature":"sig"});
        let native = json!({"type":"reasoning","encrypted_content":"opaque"});
        let mut p = Deadline::new(
            json!({"reasoning_details":[signed,{"type":"function_call"}],"provider_data":{"codex_reasoning_items":[native,{"type":"function_call"}],"extra":"omitted"},"unexpected":"omitted"}),
        );
        let mut a = Agent::default();
        assert_eq!(a.turn("go", &mut p, 2).unwrap_err(), END);
        let row = &a.history()[1];
        assert_eq!(row["content"], "");
        assert_eq!(row["reasoning_details"], json!([signed]));
        assert_eq!(row["codex_reasoning_items"], json!([native]));
        assert!(row.get("provider_data").is_none());
        assert!(row.get("unexpected").is_none());
    }
    #[test]
    fn refusal_and_interrupt_take_precedence() {
        let mut a = Agent::default();
        let mut p = Deadline::new(json!({"content":"unusable","refusal":"blocked"}));
        assert!(a.turn("go", &mut p, 5).is_err());
        assert_eq!(a.history().len(), 1);
        assert!(p.warnings.is_empty());
        let mut p =
            Deadline::new(json!({"display_metadata":{"interrupted":true},"content":"part"}));
        assert_eq!(a.turn("go", &mut p, 5).unwrap_err(), "turn interrupted");
        assert!(p.warnings.is_empty());
    }
    #[test]
    fn partial_survives_reopen_without_dispatch_receipts() {
        let db = Db::new();
        let mut s = db.open("s");
        s.set_registered_tools(Some(bind(vec![echo()]))).unwrap();
        let mut p = Deadline::new(
            json!({"content":[{"type":"text","text":"partial"},{"type":"thinking","text":"hidden"}],"tool_calls":[search()]}),
        );
        assert_eq!(s.turn("go", &mut p, 5).unwrap_err(), END);
        // The dispatch table is created lazily on the first attempt.
        assert_eq!(
            rusqlite::Connection::open(db.path())
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name='tool_dispatch_attempts'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        drop(s);
        let mut s = db.open("s");
        assert_eq!(s.agent().history()[1]["content"], "partial");
        assert!(!s.verdict().eligible());
        assert!(s.resume(&mut p).is_err());
        assert_eq!(p.calls, 1);
    }
    #[test]
    fn answer_only_expiry_retires_original_receipt() {
        let db = Db::new();
        let mut s = db.open("s");
        s.set_registered_tools(Some(bind(vec![echo()]))).unwrap();
        assert_eq!(
            s.turn("go", &mut Script::new(vec![search()]), 1)
                .unwrap_err(),
            "step budget exhausted"
        );
        let original = db.slots();
        let mut p = Deadline::new(json!({"content":"part","tool_calls":[search()]}));
        assert_eq!(s.resume(&mut p).unwrap_err(), END);
        drop(s);
        let mut s = db.open("s");
        assert_eq!(s.agent().history().last().unwrap()["content"], "part");
        assert!(s.resume(&mut p).is_err());
        assert_eq!(p.calls, 1);
        assert_eq!(db.slots(), original);
    }
}

mod deadline_routes {
    use super::*;
    use amateras_agent::agent::{
        chat_completion_helpers::ChatStream,
        transports::{base::ProviderTransport, codex::CodexTransport},
        turn_response_check::{
            assistant_choice, codex_finish_reason, reasoning_deadline_exceeded, TurnReply,
            REASONING_DEADLINE_EXCEEDED as END,
        },
    };
    fn read(v: Value) -> TurnReply {
        TurnReply::from_response(v, &json!({}), &json!({"api_mode":"codex_responses"})).unwrap()
    }
    fn assert_terminal(reply: TurnReply) {
        assert_eq!(reply.message["finish_reason"], END);
        assert!(reply.truncation.is_none());
        assert!(reply.empty_context.is_none());
        assert!(reply.message.get("tool_calls").is_none());
    }
    #[test]
    fn choice_and_message_deadlines_survive_other_finish_reasons() {
        for finish in ["stop", "length", "tool_calls", "incomplete"] {
            let mut v = json!({"choices":[{"finish_reason":finish,"message":{"role":"assistant","finish_reason":END,"tool_calls":[search()]}}]});
            assert_terminal(read(v.clone()));
            assert!(assistant_choice(v.clone()).is_err());
            v["choices"][0]["finish_reason"] = json!(END);
            v["choices"][0]["message"]["finish_reason"] = json!(finish);
            assert_terminal(read(v));
        }
    }
    #[test]
    fn expired_stream_drops_truncated_arguments_without_retry() {
        let mut stream = ChatStream::default();
        stream.feed(&json!({"choices":[{"delta":{"role":"assistant","content":"partial"}}]}));
        stream.feed(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"one","type":"function","function":{"name":"web_search","arguments":"{"}}]},"finish_reason":END}]}));
        stream.feed(&json!({"choices":[],"usage":{"prompt_tokens":2,"completion_tokens":3}}));
        let response = stream.finish().unwrap();
        assert_eq!(response["choices"][0]["finish_reason"], END);
        let reply = read(response);
        assert_eq!(reply.message["content"], "partial");
        assert_terminal(reply);
    }
    #[test]
    fn responses_adapter_drops_incomplete_functions() {
        for output in [
            json!([]),
            json!([{"type":"function_call"}]),
            json!([{"type":"function_call","name":"web_search","call_id":"x","arguments":"{}"}]),
        ] {
            let r = json!({"status":"incomplete","incomplete_details":{"reason":END},"output":output,"output_text":"kept","usage":{"input_tokens":2,"output_tokens":3}});
            let normalized = CodexTransport.normalize_response(&r).unwrap();
            assert_eq!(normalized.finish_reason, END);
            assert_eq!(normalized.content.as_deref(), Some("kept"));
            assert!(normalized.tool_calls.is_none());
            assert_eq!(normalized.usage.unwrap().total_tokens, 5);
        }
    }
    #[test]
    fn expiry_is_not_an_output_ceiling_or_filter() {
        for (reason, expected) in [
            ("length", "length"),
            ("max_output_tokens", "length"),
            ("content_filter", "content_filter"),
            (END, END),
        ] {
            let r = json!({"status":"incomplete","incomplete_details":{"reason":reason}});
            assert_eq!(codex_finish_reason(&r, true), expected);
            assert_eq!(reasoning_deadline_exceeded(&r), reason == END);
        }
        assert!(!reasoning_deadline_exceeded(
            &json!({"status":"completed","incomplete_details":{"reason":END}})
        ));
        let r = json!({"choices":[{"message":{"role":"assistant","content":"partial"},"finish_reason":"length"}]});
        assert!(read(r).truncation.is_some());
    }
    #[test]
    fn direct_and_nested_status() {
        let raw = json!({"role":"assistant","status":" INCOMPLETE ","incomplete_details":{"reason":" Reasoning_Deadline_Exceeded "},"tool_calls":[search()]});
        assert_terminal(read(raw.clone()));
        assert_terminal(read(
            json!({"choices":[{"message":raw,"finish_reason":"stop"}]}),
        ));
        assert_terminal(read(
            json!({"status":"incomplete","incomplete_details":{"reason":END},"choices":[{"message":{"role":"assistant","content":"part"}}]}),
        ));
    }
    #[test]
    fn invalid_roles_and_provider_failures_do_not_become_partials() {
        for message in [
            json!({"role":"user"}),
            json!({"role":"assistant","error":"failed"}),
            json!({"role":"assistant","refusal":"blocked"}),
            json!({"role":"assistant","finish_reason":"content_filter"}),
        ] {
            let r = json!({"choices":[{"finish_reason":END,"message":message}]});
            assert!(TurnReply::from_response(r, &Value::Null, &Value::Null).is_err());
        }
    }
}

mod reply_policy {
    use super::*;
    use amateras_agent::agent::{redact_phone_policy::ReplyPolicy, redact_vault_values::Vault};
    fn policy(config: Value) -> ReplyPolicy {
        let mut vault = Vault::default();
        assert!(vault.register("sample-value-9876"));
        ReplyPolicy::new(&config, &vault, &json!({"API_KEY":"second-example-4567"})).unwrap()
    }
    #[test]
    fn stored_and_egress_masks_are_independent() {
        let p = policy(json!({"security":{"redact_secrets":false}}));
        let text = "sample-value-9876 +81312345678";
        assert_eq!(p.redact_assistant_reply(text), text);
        let outbound = p.redact_for_chat_egress(text);
        assert!(!outbound.contains("sample-value"));
        assert!(!outbound.contains("12345678"));
    }
    #[test]
    fn preserve_phones_only_on_explicit_false() {
        let text = "call +81312345678 with sample-value-9876";
        for flag in [
            Value::Null,
            json!(0),
            json!("false"),
            json!(true),
            json!(false),
        ] {
            let p = policy(json!({"security":{"redact_phone_numbers":flag}}));
            for body in [
                p.redact_assistant_reply(text),
                p.redact_for_chat_egress(text),
            ] {
                assert_eq!(body.contains("+81312345678"), flag == false);
                assert!(!body.contains("sample-value"));
            }
        }
    }
    #[test]
    fn default_profile_masks_numbers_and_headers() {
        let out = ReplyPolicy::default()
            .redact_assistant_reply("call +81312345678\nAuthorization: Bearer aaaabbbbccccdddd");
        assert!(!out.contains("12345678"));
        assert!(!out.contains("aaaabbbb"));
        assert!(out.starts_with("call "));
    }
    #[test]
    fn registry_and_sources_are_scoped() {
        let p = policy(json!({}));
        let text = "sample-value-9876 and second-example-4567";
        let out = p.redact_assistant_reply(text);
        assert!(!out.contains("sample-value"));
        assert!(!out.contains("second-example"));
        assert_eq!(ReplyPolicy::default().redact_assistant_reply(text), text);
    }
    #[test]
    fn invisible_separator_cannot_split_exact_value() {
        let p = policy(json!({}));
        assert!(!p
            .redact_assistant_reply("sample-\u{200b}value-9876")
            .contains("9876"));
    }
    #[test]
    fn preserve_clean_unicode() {
        let s = "日本語 👩‍💻 ✈️\n\n  code";
        assert_eq!(policy(json!({})).redact_assistant_reply(s), s);
    }
    #[test]
    fn oversized_text_is_not_echoed() {
        let text = "x".repeat((8 << 20) + 1);
        assert_eq!(
            ReplyPolicy::default().redact_assistant_reply(&text),
            amateras_agent::agent::redact::UNVERIFIED
        );
    }
}

mod stored_reply {
    use super::*;
    use amateras_agent::agent::{
        redact_phone_policy::ReplyPolicy,
        redact_vault_values::Vault,
        turn_response_check::{TurnReply, REASONING_DEADLINE_EXCEEDED},
    };
    const TEXT: &str = "<think>hidden</think>result +81312345678";
    struct One(Value);
    impl Provider for One {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            if self.0.is_null() {
                return Err("unexpected retry".into());
            }
            Ok(self.0.take())
        }
    }
    fn reply() -> One {
        One(json!({"role":"assistant","content":TEXT}))
    }
    #[test]
    fn visible_return_matches_history() {
        let mut a = Agent::default();
        let actual = a.turn("input +81312345678", &mut reply(), 1).unwrap();
        assert_eq!(actual, "result ***");
        assert_eq!(a.history()[1]["content"], actual);
        assert_eq!(a.history()[0]["content"], "input +81312345678");
    }
    #[test]
    fn encrypted_reasoning_metadata_survives() {
        let mut a = Agent::default();
        let mut p = reply();
        p.0["reasoning_details"] = json!([{"type":"reasoning.encrypted","data":"opaque"}]);
        assert_eq!(a.turn("go", &mut p, 1).unwrap(), "result ***");
        assert_eq!(a.history()[1]["reasoning_details"][0]["data"], "opaque");
    }
    #[test]
    fn interrupted_and_expired_partials_survive_reopen() {
        for finish in ["interrupted", REASONING_DEADLINE_EXCEEDED] {
            let db = Db::new();
            let mut s = db.open("s");
            let mut p = reply();
            p.0["finish_reason"] = finish.into();
            assert!(s.turn("go", &mut p, 1).is_err());
            drop(s);
            let s = db.open("s");
            assert_eq!(s.agent().history()[1]["content"], "result ***");
        }
    }
    #[test]
    fn tool_narration_is_scrubbed_before_dispatch() {
        let db = Db::new();
        let mut s = db.open("s");
        s.set_registered_tools(Some(bind(vec![echo()]))).unwrap();
        let mut p = reply();
        p.0["tool_calls"] = json!([search()]);
        assert_eq!(
            s.turn("go", &mut p, 1).unwrap_err(),
            "step budget exhausted"
        );
        drop(s);
        let s = db.open("s");
        let row = &s.agent().history()[1];
        assert_eq!(row["content"], "result ***");
        assert_eq!(row["tool_calls"][0]["id"], "first");
        assert_eq!(
            row["tool_calls"][0]["function"]["arguments"],
            search()["function"]["arguments"]
        );
        assert_eq!(db.slots(), [(0, "first".into())]);
    }
    #[test]
    fn scrub_precedes_tool_marker_detection() {
        let mut a = agent(bind(vec![echo()]));
        let mut p = One(
            json!({"role":"assistant","content":"<think>private</think> [web_search]","tool_calls":[search()]}),
        );
        assert!(a.turn("go", &mut p, 1).is_err());
        assert_eq!(a.history()[1]["content"], "");
    }
    #[test]
    fn resume_masks_answer_and_partial() {
        for expires in [true, false] {
            let db = Db::new();
            let mut s = db.open("s");
            s.set_registered_tools(Some(bind(vec![echo()]))).unwrap();
            assert!(s.turn("go", &mut Script::new(vec![search()]), 1).is_err());
            let mut p = reply();
            if expires {
                p.0["finish_reason"] = REASONING_DEADLINE_EXCEEDED.into();
                assert_eq!(s.resume(&mut p).unwrap_err(), REASONING_DEADLINE_EXCEEDED);
            } else {
                assert_eq!(s.resume(&mut p).unwrap(), "result ***");
            }
            drop(s);
            let s = db.open("s");
            assert_eq!(s.agent().history().last().unwrap()["content"], "result ***");
        }
    }
    #[test]
    fn profile_does_not_persist_into_new_host() {
        let db = Db::new();
        let mut s = db.open("s");
        let mut vault = Vault::default();
        vault.register("result");
        s.set_reply_policy(
            ReplyPolicy::new(
                &json!({"security":{"redact_phone_numbers":false}}),
                &vault,
                &Value::Null,
            )
            .unwrap(),
        );
        let answer = s.turn("go", &mut reply(), 1).unwrap();
        assert!(answer.contains("+81312345678"));
        assert!(!answer.contains("result"));
        drop(s);
        let mut s = db.open("s");
        assert_eq!(s.agent().history()[1]["content"], answer);
        assert_eq!(s.turn("again", &mut reply(), 1).unwrap(), "result ***");
    }
    #[test]
    fn response_cannot_change_host_policy() {
        let mut a = Agent::default();
        let mut p = reply();
        p.0["security"] = json!({"redact_secrets":false});
        assert_eq!(a.turn("go", &mut p, 1).unwrap(), "result ***");
    }
    #[test]
    fn length_stop_masks_recovered_text() {
        struct Truncate;
        impl Provider for Truncate {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                unreachable!()
            }
            fn complete_for_turn(
                &mut self,
                _: &[Value],
                _: &InterruptControl,
                _: RetryOptions,
            ) -> Result<TurnReply, String> {
                TurnReply::from_response(
                    json!({"role":"assistant","content":"result +81312345678","finish_reason":"length"}),
                    &json!({}),
                    &json!({}),
                )
            }
        }
        let mut a = Agent::default();
        assert!(a.turn("go", &mut Truncate, 1).is_err());
        assert_eq!(a.history()[1]["content"], "result ***");
    }
}
