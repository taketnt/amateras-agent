use amateras_agent::{
    agent::{
        interrupt_control::InterruptControl,
        session_persistence::Session,
        turn_api_error::Attempt,
        turn_recovery::RetryPatch,
        turn_tool_round::{Completion, CompletionState, RegisteredTools},
        turn_truncation::RetryOptions,
    },
    approval::{
        context::{ApprovalContext, ScopedGate},
        gate::{Choice, Gate},
        tool_policy::Policy,
    },
    tools::{
        calls::handle_function_call,
        deferral::ToolSearchConfig,
        registry::{Names, Owner, ToolEntry, ToolRegistry},
        results::{extract_persisted_path, BudgetConfig, ResultPolicy},
        schemas::BuildOptions,
    },
    Agent, Provider,
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};
const OPS: [&str; 3] = ["tool_search", "tool_describe", "tool_call"];
fn names(also: &[&str]) -> Names {
    OPS.iter().chain(also).map(|s| s.to_string()).collect()
}
fn allow() -> Value {
    json!({"tool_search":"allow","tool_describe":"allow","tool_call":"allow","sum_items":"allow","ping":"allow","web_search":"allow","web_extract":"allow"})
}
fn entry(name: &str, handler: impl Fn(&Value) -> String + Send + Sync + 'static) -> ToolEntry {
    ToolEntry::new(
        name,
        "calculator",
        json!({"description":"Calculate the sum. INTERNAL", "parameters":{"type":"object","required":["count"],"properties":{"count":{"type":"integer","minimum":1,"maximum":10}},"additionalProperties":false}}),
        Owner::Plugin("calc".into()),
        handler,
    )
}
fn sum() -> ToolEntry {
    entry("sum_items", |v| json!({"value":v["count"]}).to_string())
}
fn ping() -> ToolEntry {
    let mut t = entry("ping", |_| json!({"pong":true}).to_string());
    t.owner = Owner::Builtin;
    t
}
fn base(entries: Vec<ToolEntry>, policy: Value, options: BuildOptions) -> RegisteredTools {
    let mut r = ToolRegistry::default();
    for e in entries {
        r.register(Some("s"), e, false).unwrap()
    }
    let ctx = ApprovalContext {
        session_key: "s".into(),
        surface: "cli".into(),
        platform: "cli".into(),
        interactive: true,
        approver_present: true,
        ..Default::default()
    };
    let gate = ScopedGate::new("s", &json!({"tools":policy}), |_, _, _| Choice::Deny).unwrap();
    RegisteredTools::new(r, ctx, gate, options, Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap()
}
fn enable(t: RegisteredTools, visible: Names) -> Result<RegisteredTools, &'static str> {
    t.with_tool_search(
        ToolSearchConfig::from_raw(&json!({"defer":[]})),
        8192,
        visible,
        |s| Some(s.replace("INTERNAL", "***")),
    )
}
fn configured(entries: Vec<ToolEntry>, policy: Value) -> RegisteredTools {
    let mut visible = names(&[]);
    visible.extend(entries.iter().map(|e| e.name.clone()));
    enable(base(entries, policy, BuildOptions::default()), visible).unwrap()
}
fn normal() -> RegisteredTools {
    configured(vec![sum(), ping()], allow())
}
fn agent(t: RegisteredTools) -> Agent {
    let mut a = Agent::default();
    a.set_registered_tools(Some(t));
    a
}
fn function(n: &str, v: Value) -> Value {
    json!({"name":n,"arguments":v.to_string()})
}
fn envelope(n: &str, v: Value) -> Value {
    json!({"calls":[{"name":n,"arguments":v}]})
}
fn invoke(n: &str, v: Value) -> Value {
    function("tool_call", envelope(n, v))
}
fn add() -> Value {
    invoke("sum_items", json!({"count":"3"}))
}
fn search() -> Value {
    function("tool_search", json!({"queries":["sum_items"]}))
}
fn describe() -> Value {
    function("tool_describe", json!({"names":["sum_items"]}))
}
fn batch(functions: Vec<Value>) -> Value {
    let calls: Vec<_> = functions
        .into_iter()
        .enumerate()
        .map(|(i, f)| json!({"type":"function","id":format!("req_{i}"),"function":f}))
        .collect();
    json!({"role":"assistant","tool_calls":calls})
}
fn answer() -> Value {
    json!({"role":"assistant","content":"done"})
}
#[derive(Default)]
struct Model {
    steps: VecDeque<Value>,
    requests: Vec<Vec<Value>>,
    definitions: Vec<Vec<Value>>,
}
impl Model {
    fn new(mut steps: Vec<Value>) -> Self {
        steps.push(answer());
        Self {
            steps: steps.into(),
            ..Default::default()
        }
    }
    fn single(f: Value) -> Self {
        Self::new(vec![batch(vec![f])])
    }
}
impl Provider for Model {
    fn complete(&mut self, h: &[Value]) -> Result<Value, String> {
        self.requests.push(h.to_vec());
        self.steps.pop_front().ok_or("unexpected request".into())
    }
    fn attempt_for_turn(
        &mut self,
        h: &[Value],
        c: &InterruptControl,
        r: RetryOptions,
        p: &RetryPatch,
    ) -> Result<Attempt, String> {
        self.definitions
            .push(p.tool_definitions().unwrap_or_default().to_vec());
        self.complete_for_turn(h, c, r)
            .map(Box::new)
            .map(Attempt::Reply)
    }
}
fn rows(a: &Agent) -> Vec<Value> {
    a.history()
        .iter()
        .filter(|r| r["role"] == "tool")
        .map(|r| serde_json::from_str(r["content"].as_str().unwrap()).unwrap())
        .collect()
}
fn run(t: RegisteredTools, functions: Vec<Value>) -> Agent {
    let mut a = agent(t);
    let mut m = Model::new(vec![batch(functions)]);
    assert_eq!(a.turn("go", &mut m, 2).unwrap(), "done");
    a
}
fn body(t: RegisteredTools, f: Value) -> Value {
    rows(&run(t, vec![f])).remove(0)
}
fn blocked(t: RegisteredTools, f: Value) {
    let a = run(t, vec![f]);
    assert_eq!(rows(&a)[0]["executed"], false);
    assert!(!a.tool_tally.may_have_run());
    assert_eq!(a.history()[2]["effect_disposition"], "none")
}
#[test]
fn full_conversation() {
    let t = normal();
    let stats = t.assembly_stats().unwrap();
    assert_eq!(stats.deferred_count, 1);
    let defs = t.definitions().to_vec();
    let mut a = agent(t);
    let mut m = Model::new(vec![
        batch(vec![search()]),
        batch(vec![describe()]),
        batch(vec![add()]),
    ]);
    assert_eq!(a.turn("go", &mut m, 4).unwrap(), "done");
    assert_eq!(m.definitions, vec![defs.clone(); 4]);
    assert_eq!(
        defs.iter()
            .map(|d| d["function"]["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["ping", "tool_search", "tool_describe", "tool_call"]
    );
    let values = rows(&a);
    assert_eq!(values[0]["results"][0]["outcome"], "found");
    assert_eq!(
        values[1]["tools"]["sum_items"]["parameters"]["properties"]["count"]["type"],
        "integer"
    );
    assert_eq!(values[2]["value"], 3);
    assert!(!json!(values).to_string().contains("INTERNAL"));
    assert_eq!(a.history()[5]["tool_calls"][0]["function"], add());
    assert_eq!(
        a.history()[6]["tool_call_id"],
        a.history()[5]["tool_calls"][0]["id"]
    );
    assert_eq!(a.tool_tally.attempted, 3);
    assert_eq!(a.tool_tally.refused, 0)
}
#[test]
fn mixed_order() {
    let a = run(
        normal(),
        vec![
            function("sum_items", json!({"count":3})),
            search(),
            add(),
            function("ping", json!({"count":1})),
        ],
    );
    let r = rows(&a);
    assert_eq!(r[0]["executed"], false);
    assert!(r[1]["tools"]["sum_items"].is_object());
    assert_eq!(r[2]["value"], 3);
    assert_eq!(r[3]["pong"], true);
    for i in 0..4 {
        assert_eq!(a.history()[2 + i]["tool_call_id"], format!("req_{i}"))
    }
}
#[test]
fn no_direct_deferred() {
    blocked(normal(), function("sum_items", json!({"count":1})))
}
#[test]
fn no_wrapped_direct() {
    blocked(normal(), invoke("ping", json!({"count":1})))
}
#[test]
fn unknown() {
    blocked(normal(), invoke("missing", json!({"count":1})))
}
#[test]
fn no_implicit_local_batch() {
    let c = json!({"name":"sum_items","arguments":{"count":1}});
    blocked(normal(), function("tool_call", json!({"calls":[c,c]})))
}
#[test]
fn ambiguous_input() {
    blocked(
        normal(),
        function(
            "tool_call",
            json!({"calls":[{"name":"sum_items","arguments":{"count":1}}],"name":"ping"}),
        ),
    )
}
#[test]
fn recursive() {
    for name in OPS {
        blocked(normal(), invoke(name, json!({})))
    }
}
#[test]
fn bad_inner_args() {
    for args in [
        json!(true),
        json!(["x"]),
        json!("oops"),
        json!({"count":0}),
        json!({"count":11}),
        json!({"count":true}),
        json!({"count":"two"}),
        json!({"count":1,"secret":42}),
    ] {
        blocked(normal(), invoke("sum_items", args))
    }
}
#[test]
fn hints() {
    let r = body(normal(), invoke("sum_items", json!({})));
    assert_eq!(r["constraint"], "required");
    assert_eq!(r["path"], "arguments.count");
    assert!(r["hint"].is_string());
    assert_eq!(r["executed"], false)
}
#[test]
fn shorthand() {
    let r = body(
        normal(),
        function(
            "tool_call",
            json!({"name":"sum_items","arguments":{"count":2}}),
        ),
    );
    assert_eq!(r["value"], 2)
}
#[test]
fn encoded_input() {
    let r = body(
        normal(),
        function(
            "tool_call",
            json!({"calls":json!([{"name":"sum_items","arguments":"{\"count\":2}"}]).to_string()}),
        ),
    );
    assert_eq!(r["value"], 2)
}
#[test]
fn no_approval_for_target() {
    blocked(configured(vec![sum()], json!({"tool_call":"allow"})), add())
}
#[test]
fn no_approval_for_wrapper() {
    blocked(configured(vec![sum()], json!({"sum_items":"allow"})), add())
}
#[test]
fn no_approval_for_search() {
    blocked(
        configured(vec![sum()], json!({"sum_items":"allow"})),
        search(),
    )
}
#[test]
fn no_approval_for_description() {
    blocked(
        configured(vec![sum()], json!({"sum_items":"allow"})),
        describe(),
    )
}
#[test]
fn deny_target() {
    let mut p = allow();
    p["sum_items"] = json!("deny");
    let a = run(configured(vec![sum()], p), vec![add()]);
    assert_eq!(a.tool_tally.refused_names, ["sum_items"]);
    assert!(!a.tool_tally.may_have_run())
}
#[test]
fn deny_wrapper() {
    let mut p = allow();
    p["tool_call"] = json!("deny");
    blocked(configured(vec![sum()], p), add())
}
#[test]
fn local_denial() {
    for n in ["sum_items", "tool_call"] {
        let mut a = agent(normal());
        a.approvals = Gate::new(Policy::parse(&json!({(n):"deny"})).unwrap(), |_, _, _| {
            Choice::Deny
        });
        assert_eq!(handle_function_call(&mut a, &add())["executed"], false)
    }
}
#[test]
fn final_arguments_prompted() {
    let seen = Arc::new(Mutex::new(vec![]));
    let capture = seen.clone();
    let mut a = agent(normal());
    a.approvals = Gate::new(
        Policy::parse(&json!({"sum_items":"ask","tool_call":"ask"})).unwrap(),
        move |name, v, _| {
            capture.lock().unwrap().push((name.to_owned(), v.clone()));
            Choice::Once
        },
    );
    assert_eq!(handle_function_call(&mut a, &add())["value"], 3);
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (
                "tool_call".into(),
                envelope("sum_items", json!({"count":3}))
            ),
            ("sum_items".into(), json!({"count":3}))
        ]
    );
}
#[test]
fn standalone_keeps_history() {
    let mut a = agent(normal());
    a.turn("go", &mut Model::new(vec![]), 1).unwrap();
    let prev = a.history().to_vec();
    for f in [search(), describe(), add()] {
        assert!(handle_function_call(&mut a, &f).get("error").is_none())
    }
    assert_eq!(a.history(), prev)
}
#[test]
fn standalone_rejects_bad_calls() {
    let mut a = agent(normal());
    for f in [
        json!({}),
        json!({"name":"tool_search","arguments":"bad"}),
        function("tool_search", json!(true)),
        function("todo", json!({})),
        function("todo_list", json!({})),
        function("sum_items", json!({"count":1})),
    ] {
        assert_eq!(handle_function_call(&mut a, &f)["executed"], false)
    }
    assert!(a.history().is_empty())
}
#[test]
fn standalone_interrupted() {
    let mut a = agent(normal());
    a.interrupts.request(None, true, None, None);
    assert_eq!(handle_function_call(&mut a, &add())["executed"], false);
    assert!(a.history().is_empty())
}
#[test]
fn standalone_plain_text() {
    let mut a = agent(configured(
        vec![entry("sum_items", |_| "hello".into())],
        allow(),
    ));
    assert_eq!(handle_function_call(&mut a, &add()), "hello")
}
#[test]
fn labels() {
    let t = normal();
    let labels = t.labels("tool_call", &envelope("sum_items", json!({"count":1})));
    assert_eq!(labels[0].name, "sum_items");
    assert!(t
        .labels("tool_call", &envelope("ping", json!({"count":1})))
        .is_empty());
    assert!(t.labels("sum_items", &json!({})).is_empty());
    assert_eq!(
        t.labels("tool_search", &json!({"queries":"INTERNAL"}))[0].action,
        "***"
    )
}
#[test]
fn host_hidden() {
    let t = enable(
        base(vec![sum(), ping()], allow(), Default::default()),
        names(&["ping"]),
    )
    .unwrap();
    assert_eq!(t.definitions().len(), 1);
    assert_eq!(t.definitions()[0]["function"]["name"], "ping");
    blocked(t, add())
}
#[test]
fn disabled_keeps_direct() {
    let t = base(vec![sum()], allow(), Default::default())
        .with_tool_search(
            ToolSearchConfig::from_raw(&json!(false)),
            1000,
            names(&["sum_items"]),
            |_| None,
        )
        .unwrap();
    assert!(!t.assembly_stats().unwrap().activated);
    assert_eq!(
        body(t, function("sum_items", json!({"count":3})))["value"],
        3
    )
}
#[test]
fn cannot_reconfigure() {
    assert!(enable(normal(), names(&["sum_items"])).is_err())
}
#[test]
fn reserved_name() {
    for name in OPS {
        assert!(enable(
            base(vec![entry(name, |_| panic!())], allow(), Default::default()),
            names(&[])
        )
        .is_err())
    }
}
#[test]
fn incomplete_permissions() {
    for name in OPS {
        let mut visible = names(&["sum_items"]);
        visible.remove(name);
        assert!(enable(base(vec![sum()], allow(), Default::default()), visible).is_err())
    }
}
#[test]
fn hosted_restrictions() {
    let options = BuildOptions {
        hosted: true,
        hosted_allowed: Some(["sum_items".to_owned()].into()),
        ..Default::default()
    };
    assert!(enable(base(vec![sum()], allow(), options), names(&["sum_items"])).is_err())
}
#[test]
fn blocked_bridge() {
    let options = BuildOptions {
        dropped: ["tool_describe".to_owned()].into(),
        ..Default::default()
    };
    assert!(enable(base(vec![sum()], allow(), options), names(&["sum_items"])).is_err())
}
#[test]
fn excluded_connector() {
    let e = entry("connectors__app__get", |_| panic!());
    let t = configured(vec![e, sum()], allow());
    assert!(!json!(t.definitions()).to_string().contains("connectors__"));
    blocked(t, invoke("connectors__app__get", json!({"count":3})))
}
#[test]
fn availability_at_dispatch() {
    let mut e = sum();
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = seen.clone();
    e.check_fn = Some(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed) == 0
    }));
    blocked(configured(vec![e], allow()), add());
    assert_eq!(seen.load(Ordering::Relaxed), 2)
}
#[test]
fn disabled_cache() {
    let mut e = sum();
    e.cache_probe = false;
    assert!(enable(
        base(vec![e], allow(), Default::default()),
        names(&["sum_items"])
    )
    .is_err())
}
#[test]
fn ledger_per_turn() {
    let mut a = agent(normal());
    let misses = function("tool_search", json!({"queries":vec!["zzz";6]}));
    let mut m = Model::new(vec![batch(vec![misses]), batch(vec![search()])]);
    a.turn("first", &mut m, 3).unwrap();
    assert_eq!(rows(&a)[1]["results"][0]["refused"], true);
    a.turn("next", &mut Model::single(search()), 2).unwrap();
    assert_eq!(rows(&a)[2]["results"][0]["outcome"], "found")
}

type Reports = Arc<Mutex<Vec<Completion>>>;
fn watch(t: RegisteredTools) -> (RegisteredTools, Reports) {
    let seen = Arc::new(Mutex::new(vec![]));
    let dest = seen.clone();
    (
        t.on_complete(move |r| dest.lock().unwrap().push(r.clone())),
        seen,
    )
}
#[test]
fn reports() {
    let (t, reports) = watch(normal());
    run(t, vec![add(), function("secret", json!({})), describe()]);
    let events = reports.lock().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].operation, "sum_items");
    assert!(events[0].via_directory);
    assert_eq!(events[0].state, CompletionState::Succeeded);
    assert_eq!(events[1].operation, "");
    assert_eq!(events[1].state, CompletionState::NotStarted);
    assert_eq!(events[2].operation, "tool_describe");
    assert!(!events[2].via_directory)
}
#[test]
fn observer_failure_isolated() {
    let t = normal().on_complete(|_| panic!("observer failure"));
    assert_eq!(body(t, add())["value"], 3)
}
#[test]
fn failure_report() {
    let e = entry("sum_items", |_| json!({"error":"rejected"}).to_string());
    let (t, reports) = watch(configured(vec![e], allow()));
    run(t, vec![add()]);
    assert_eq!(reports.lock().unwrap()[0].state, CompletionState::Failed);
}
#[test]
fn refusal_report() {
    let (t, reports) = watch(configured(vec![sum()], json!({"tool_call":"allow"})));
    blocked(t, add());
    assert_eq!(reports.lock().unwrap()[0].state, CompletionState::Refused);
}
#[test]
fn worker_failure_report() {
    let (t, reports) = watch(configured(vec![entry("sum_items", |_| panic!())], allow()));
    let mut a = agent(t);
    let v = handle_function_call(&mut a, &add());
    assert_eq!(v["effect_disposition"], "unknown");
    assert_eq!(reports.lock().unwrap()[0].state, CompletionState::Unknown);
    assert!(a.history().is_empty())
}
#[test]
fn parallel_targets() {
    let (tx, rx) = mpsc::channel();
    let rx = Mutex::new(rx);
    let first = entry("web_search", move |_| {
        json!({"other_finished":rx.lock().unwrap().recv_timeout(Duration::from_secs(2)).is_ok()})
            .to_string()
    });
    let next = entry("web_extract", move |_| {
        let _ = tx.send(());
        json!({"second":true}).to_string()
    });
    let (t, reports) = watch(
        configured(vec![first, next], allow())
            .with_parallel_tools(["web_search".into(), "web_extract".into()].into()),
    );
    let a = run(
        t,
        vec![
            invoke("web_search", json!({"count":1})),
            invoke("web_extract", json!({"count":1})),
        ],
    );
    assert_eq!(rows(&a)[0]["other_finished"], true);
    assert_eq!(rows(&a)[1]["second"], true);
    let records = reports.lock().unwrap();
    assert_eq!(records[0].operation, "web_search");
    assert_eq!(records[1].operation, "web_extract");
    assert_eq!(records[0].call_id, "req_0");
    assert_eq!(records[1].call_id, "req_1");
}
#[test]
fn timeout_target() {
    let (tx, rx) = mpsc::channel();
    let rx = Mutex::new(rx);
    let e = entry("sum_items", move |_| {
        let _ = rx.lock().unwrap().recv_timeout(Duration::from_secs(3));
        "{}".into()
    });
    let seen = Arc::new(Mutex::new(vec![]));
    let capture = seen.clone();
    let (t, reports) = watch(
        configured(vec![e], allow())
            .with_limits(&json!({"timeouts":{"tools":{"sequential_call":0.1}}}), None)
            .on_cancel(move |ids| {
                capture.lock().unwrap().extend_from_slice(ids);
                let _ = tx.send(());
            }),
    );
    let mut a = agent(t);
    assert!(a
        .turn("go", &mut Model::new(vec![batch(vec![add(), add()])]), 2)
        .is_err());
    assert_eq!(*seen.lock().unwrap(), ["req_0"]);
    let events = reports.lock().unwrap();
    assert_eq!(events[0].state, CompletionState::Unknown);
    assert_eq!(events[1].state, CompletionState::NotStarted)
}
#[test]
fn deadline_receives_checked_arguments() {
    let mut e = sum();
    let seen = Arc::new(Mutex::new(vec![]));
    let c = seen.clone();
    e.deadline_floor = Some(Arc::new(move |args| {
        c.lock().unwrap().push(args.clone());
        Duration::from_secs(5)
    }));
    let v = body(configured(vec![e], allow()), add());
    assert_eq!(v["value"], 3);
    let calls = seen.lock().unwrap();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|a| a == &json!({"count":3})))
}
#[test]
fn invalid_does_not_consult_deadline() {
    let mut e = sum();
    let seen = Arc::new(AtomicUsize::new(0));
    let c = seen.clone();
    e.deadline_floor = Some(Arc::new(move |_| {
        c.fetch_add(1, Ordering::Relaxed);
        Duration::ZERO
    }));
    blocked(configured(vec![e], allow()), invoke("sum_items", json!({})));
    assert_eq!(seen.load(Ordering::Relaxed), 0)
}
struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&root).unwrap();
        let dir = root.join(format!(
            "deferred-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn open(&self) -> Session {
        Session::open(&self.0.join("s.db"), "s", true).unwrap()
    }
    fn claims(&self) -> Vec<usize> {
        let db = rusqlite::Connection::open(self.0.join("s.db")).unwrap();
        let mut q = db
            .prepare("select slot from tool_dispatch_attempts order by seq,slot")
            .unwrap();
        q.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
    fn policy(&self, sid: &str, b: BudgetConfig) -> ResultPolicy {
        ResultPolicy::new(&self.0, sid, b, |s| Ok(s.replace("INTERNAL", "***"))).unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
#[test]
fn durable_mixed() {
    let home = Home::new();
    let mut s = home.open();
    s.set_registered_tools(Some(normal())).unwrap();
    let mut m = Model::new(vec![batch(vec![
        search(),
        describe(),
        invoke("sum_items", json!({})),
        add(),
    ])]);
    s.turn("go", &mut m, 2).unwrap();
    assert_eq!(home.claims(), [0, 1, 3]);
    drop(s);
    let reopened = home.open();
    assert_eq!(rows(reopened.agent())[3]["value"], 3);
    assert_eq!(
        reopened.agent().history()[1]["tool_calls"][3]["function"],
        add()
    );
    assert!(reopened.agent().registered_definitions().is_none())
}
#[test]
fn durable_denied() {
    let home = Home::new();
    let mut s = home.open();
    s.set_registered_tools(Some(configured(
        vec![sum()],
        json!({"tool_call":"allow","tool_search":"allow"}),
    )))
    .unwrap();
    let mut m = Model::new(vec![batch(vec![add(), search()])]);
    s.turn("go", &mut m, 2).unwrap();
    assert_eq!(home.claims(), [1]);
    assert_eq!(rows(s.agent())[0]["executed"], false)
}
#[test]
fn durable_reopen() {
    let home = Home::new();
    let mut s = home.open();
    s.set_registered_tools(Some(normal())).unwrap();
    let mut m = Model::single(add());
    assert_eq!(
        s.turn("go", &mut m, 1).unwrap_err(),
        "step budget exhausted"
    );
    drop(s);
    let mut s = home.open();
    assert_eq!(s.resume(&mut m).unwrap(), "done");
    assert_eq!(home.claims(), [0]);
    assert_eq!(rows(s.agent())[0]["value"], 3)
}
fn long() -> ToolEntry {
    let mut e = entry("sum_items", |_| "INTERNAL".repeat(2000));
    e.max_result_size_chars = Some(2500);
    e
}
#[test]
fn archive_target() {
    let home = Home::new();
    let mut a = agent(configured(vec![long()], allow()));
    a.set_result_policy(Some(home.policy("s", Default::default())));
    let mut m = Model::single(add());
    a.turn("go", &mut m, 2).unwrap();
    let stub = m.requests[1][2]["content"].as_str().unwrap();
    assert!(!stub.contains("INTERNAL"));
    let file = home.0.join(extract_persisted_path(stub).unwrap());
    assert_eq!(fs::read_to_string(file).unwrap(), "***".repeat(2000));
    assert_eq!(a.history()[2]["content"], "INTERNAL".repeat(2000));
    assert_eq!(
        m.requests[1][1]["tool_calls"][0]["function"]["name"],
        "tool_call"
    );
    assert!(m.requests[1][2].get("name").is_none());
}
#[test]
fn archive_direct() {
    let home = Home::new();
    let mut a = agent(base(vec![long()], allow(), Default::default()));
    a.set_result_policy(Some(home.policy("s", Default::default())));
    let mut m = Model::single(function("sum_items", json!({"count":2})));
    a.turn("go", &mut m, 2).unwrap();
    assert!(extract_persisted_path(m.requests[1][2]["content"].as_str().unwrap()).is_some())
}
#[test]
fn archive_override() {
    let home = Home::new();
    let mut b = BudgetConfig::default();
    b.tool_overrides.insert("sum_items".into(), 20000);
    let mut a = agent(configured(vec![long()], allow()));
    a.set_result_policy(Some(home.policy("s", b)));
    let mut m = Model::single(add());
    a.turn("go", &mut m, 2).unwrap();
    assert_eq!(m.requests[1][2]["content"], "***".repeat(2000))
}
#[test]
fn archive_session_isolation() {
    let home = Home::new();
    let mut a = agent(normal());
    a.set_result_policy(Some(home.policy("other", Default::default())));
    assert!(a.model_history().is_err());
    assert_eq!(fs::read_dir(&home.0).unwrap().count(), 0)
}

mod lifecycle {
    use super::*;
    use amateras_agent::tools::calls::{result_failed, RequestEdit, ToolHooks, ToolInvocation};
    fn changed(v: Value) -> ToolHooks {
        ToolHooks::default().request(move |_| RequestEdit::Replace(v.clone()))
    }
    fn counted() -> (
        Arc<AtomicUsize>,
        impl Fn(ToolInvocation<'_>) + Send + Sync + 'static,
    ) {
        let seen = Arc::new(AtomicUsize::new(0));
        let counter = seen.clone();
        (seen, move |_| {
            counter.fetch_add(1, Ordering::Relaxed);
        })
    }
    #[test]
    fn original_arguments_preserved() {
        let a = run(
            normal().with_hooks(changed(json!({"count":8}))),
            vec![add()],
        );
        assert_eq!(rows(&a)[0]["value"], 8);
        assert_eq!(a.history()[1]["tool_calls"][0]["function"], add())
    }
    #[test]
    fn repair_before_validation() {
        let v = body(
            normal().with_hooks(changed(json!({"count":"8"}))),
            invoke("sum_items", json!({})),
        );
        assert_eq!(v["value"], 8)
    }
    #[test]
    fn chaining() {
        let hooks = changed(json!({"count":5})).request(|c| {
            RequestEdit::Replace(json!({"count":c.arguments["count"].as_i64().unwrap()+1}))
        });
        assert_eq!(body(normal().with_hooks(hooks), add())["value"], 6)
    }
    #[test]
    fn refuse_requested() {
        let hooks = ToolHooks::default().request(|_| RequestEdit::Refuse);
        blocked(normal().with_hooks(hooks), add())
    }
    #[test]
    fn reject_non_object() {
        blocked(normal().with_hooks(changed(json!(false))), add())
    }
    #[test]
    fn revalidate_rewritten() {
        blocked(normal().with_hooks(changed(json!({"count":1000}))), add())
    }
    #[test]
    fn cannot_redirect() {
        blocked(
            normal().with_hooks(changed(json!({"name":"ping","count":1}))),
            add(),
        )
    }
    #[test]
    fn cannot_add_unknown() {
        blocked(
            normal().with_hooks(changed(json!({"count":1,"extra":true}))),
            add(),
        )
    }
    #[test]
    fn mandatory_check() {
        blocked(
            normal().with_hooks(ToolHooks::default().require(|_| false)),
            add(),
        )
    }
    #[test]
    fn broken_mandatory_check() {
        blocked(
            normal().with_hooks(ToolHooks::default().require(|_| panic!("unavailable"))),
            add(),
        )
    }
    #[test]
    fn checked_after_normalization() {
        let h = changed(json!({"count":"4"})).require(|c| c.arguments["count"] == 4);
        assert_eq!(body(normal().with_hooks(h), add())["value"], 4)
    }
    #[test]
    fn direct_after_normalization() {
        let h = changed(json!({"count":"4"}))
            .require(|c| !c.via_directory && c.arguments["count"] == 4);
        let t = base(vec![sum()], allow(), Default::default()).with_hooks(h);
        assert_eq!(
            body(t, function("sum_items", json!({"count":1})))["value"],
            4
        )
    }
    #[test]
    fn approval_receives_replaced_arguments() {
        let h = changed(json!({"count":"7"}));
        let mut a = agent(normal().with_hooks(h));
        let seen = Arc::new(Mutex::new(vec![]));
        let c = seen.clone();
        a.approvals = Gate::new(
            Policy::parse(&json!({"sum_items":"ask","tool_call":"ask"})).unwrap(),
            move |_, v, _| {
                c.lock().unwrap().push(v.clone());
                Choice::Once
            },
        );
        assert_eq!(handle_function_call(&mut a, &add())["value"], 7);
        assert_eq!(
            *seen.lock().unwrap(),
            [
                envelope("sum_items", json!({"count":7})),
                json!({"count":7})
            ]
        );
    }
    #[test]
    fn request_cannot_avoid_permission() {
        let mut p = allow();
        p["sum_items"] = json!("deny");
        let h = changed(json!({"count":"2"}));
        blocked(configured(vec![sum()], p).with_hooks(h), add())
    }
    #[test]
    fn declined_never_starts() {
        let (n, start) = counted();
        let h = ToolHooks::default().start(start);
        blocked(
            configured(vec![sum()], json!({"tool_call":"allow"})).with_hooks(h),
            add(),
        );
        assert_eq!(n.load(Ordering::Relaxed), 0)
    }
    #[test]
    fn no_start_after_precondition() {
        let (n, start) = counted();
        let h = ToolHooks::default().require(|_| false).start(start);
        blocked(normal().with_hooks(h), add());
        assert_eq!(n.load(Ordering::Relaxed), 0)
    }
    #[test]
    fn malformed_never_starts() {
        let (n, start) = counted();
        blocked(
            normal().with_hooks(ToolHooks::default().start(start)),
            invoke("sum_items", json!({})),
        );
        assert_eq!(n.load(Ordering::Relaxed), 0)
    }
    #[test]
    fn rejected_name_never_reaches_hooks() {
        let (n, observe) = counted();
        let h = ToolHooks::default().request(move |c| {
            observe(c);
            RequestEdit::Keep
        });
        blocked(normal().with_hooks(h), invoke("other", json!({})));
        assert_eq!(n.load(Ordering::Relaxed), 0)
    }
    #[test]
    fn search_checks() {
        let h = ToolHooks::default().require(|c| c.name != "tool_search");
        blocked(normal().with_hooks(h), search())
    }
    #[test]
    fn description_checks() {
        let h = ToolHooks::default().require(|c| c.name != "tool_describe");
        blocked(normal().with_hooks(h), describe())
    }
    #[test]
    fn search_rewrite() {
        let h = changed(json!({"queries":"web"}));
        let v = body(normal().with_hooks(h), search());
        assert_eq!(v["queries"], json!(["web"]))
    }
    #[test]
    fn description_rewrite() {
        let h = changed(json!({"names":"ping"}));
        let v = body(normal().with_hooks(h), describe());
        assert!(v["errors"]["ping"].is_string())
    }
    #[test]
    fn start_context() {
        let seen = Arc::new(Mutex::new(Value::Null));
        let c = seen.clone();
        let h = ToolHooks::default().start(move |r| {
            *c.lock().unwrap() = json!([r.session, r.name, r.call_id, r.arguments, r.via_directory])
        });
        run(normal().with_hooks(h), vec![add()]);
        assert_eq!(
            *seen.lock().unwrap(),
            json!(["s","sum_items","req_0",{"count":3},true])
        );
    }
    #[test]
    fn post_context() {
        let seen = Arc::new(Mutex::new(Value::Null));
        let c = seen.clone();
        let h = ToolHooks::default()
            .post(move |r| *c.lock().unwrap() = json!([r.invocation.name, r.content, r.failed]));
        run(normal().with_hooks(h), vec![add()]);
        assert_eq!(
            *seen.lock().unwrap(),
            json!(["sum_items", "{\"value\":3}", false])
        );
    }
    #[test]
    fn hooks_run_once_per_target() {
        let (n, start) = counted();
        let h = ToolHooks::default().start(start);
        run(normal().with_hooks(h), vec![search(), describe(), add()]);
        assert_eq!(n.load(Ordering::Relaxed), 3)
    }
    #[test]
    fn hook_sequence() {
        let seq = Arc::new(Mutex::new(vec![]));
        let push = || {
            let c = seq.clone();
            move |n: &'static str| c.lock().unwrap().push(n)
        };
        let (r, v, s, p, x, f, done) = (push(), push(), push(), push(), push(), push(), push());
        let h = ToolHooks::default()
            .request(move |_| {
                r("request");
                RequestEdit::Keep
            })
            .require(move |_| {
                v("require");
                true
            })
            .start(move |_| s("start"))
            .post(move |_| p("post"))
            .transform(move |_| {
                x("transform");
                None
            });
        let e = entry("sum_items", move |_| {
            f("run");
            "{}".into()
        });
        let t = configured(vec![e], allow())
            .with_hooks(h)
            .on_complete(move |_| done("complete"));
        run(t, vec![add()]);
        assert_eq!(
            *seq.lock().unwrap(),
            [
                "request",
                "require",
                "start",
                "run",
                "post",
                "transform",
                "complete"
            ]
        );
    }
    #[test]
    fn observer_panic_isolated() {
        let (n, start) = counted();
        let h = ToolHooks::default().start(|_| panic!("start")).start(start);
        assert_eq!(body(normal().with_hooks(h), add())["value"], 3);
        assert_eq!(n.load(Ordering::Relaxed), 1)
    }
    #[test]
    fn post_panic_isolated() {
        let h = ToolHooks::default().post(|_| panic!("post"));
        assert_eq!(body(normal().with_hooks(h), add())["value"], 3)
    }
    #[test]
    fn request_panic_keeps_prior_edit() {
        let h = changed(json!({"count":2})).request(|_| panic!("edit"));
        assert_eq!(body(normal().with_hooks(h), add())["value"], 2)
    }
    #[test]
    fn transform_panic_keeps_original() {
        let h = ToolHooks::default().transform(|_| panic!("transform"));
        assert_eq!(body(normal().with_hooks(h), add())["value"], 3)
    }
    #[test]
    fn first_some_wins() {
        let h = ToolHooks::default()
            .transform(|_| None)
            .transform(|_| Some("1".into()))
            .transform(|_| Some("2".into()));
        assert_eq!(body(normal().with_hooks(h), add()), 1)
    }
    #[test]
    fn original_post_before_transform() {
        let seen = Arc::new(Mutex::new(String::new()));
        let c = seen.clone();
        let h = ToolHooks::default()
            .transform(|_| Some("1".into()))
            .post(move |r| *c.lock().unwrap() = r.content.into());
        assert_eq!(body(normal().with_hooks(h), add()), 1);
        assert_eq!(*seen.lock().unwrap(), "{\"value\":3}");
    }
    #[test]
    fn transform_does_not_hide_failure() {
        let e = entry("sum_items", |_| json!({"error":"internal"}).to_string());
        let h = ToolHooks::default().transform(|_| Some("{}".into()));
        let (t, reports) = watch(configured(vec![e], allow()).with_hooks(h));
        assert_eq!(body(t, add()), json!({}));
        assert_eq!(reports.lock().unwrap()[0].state, CompletionState::Failed);
    }
    #[test]
    fn transformed_failure_counted() {
        let h = ToolHooks::default().transform(|_| Some(json!({"error":"invalid"}).to_string()));
        let (t, reports) = watch(normal().with_hooks(h));
        run(t, vec![add()]);
        assert_eq!(reports.lock().unwrap()[0].state, CompletionState::Failed);
    }
    #[test]
    fn transform_cannot_replace_denial() {
        let h = ToolHooks::default().transform(|_| Some("{}".into()));
        blocked(
            configured(vec![sum()], json!({"tool_call":"allow"})).with_hooks(h),
            add(),
        )
    }
    #[test]
    fn delayed_results_use_actual_limits() {
        let home = Home::new();
        let h = ToolHooks::default().transform(|_| Some("INTERNAL".repeat(2000)));
        let mut e = sum();
        e.max_result_size_chars = Some(2500);
        let mut a = agent(configured(vec![e], allow()).with_hooks(h));
        a.set_result_policy(Some(home.policy("s", Default::default())));
        let mut m = Model::single(add());
        a.turn("go", &mut m, 2).unwrap();
        assert!(extract_persisted_path(m.requests[1][2]["content"].as_str().unwrap()).is_some())
    }
    #[test]
    fn durable_start_after_claim() {
        let home = Home::new();
        let mut session = home.open();
        let path = home.0.join("s.db");
        let seen = Arc::new(AtomicUsize::new(0));
        let c = seen.clone();
        let h = ToolHooks::default().start(move |r| {
            let db = rusqlite::Connection::open(&path).unwrap();
            let n: usize = db
                .query_row(
                    "select count(*) from tool_dispatch_attempts where call_id=?1",
                    [r.call_id],
                    |row| row.get(0),
                )
                .unwrap();
            c.store(n, Ordering::Relaxed)
        });
        session
            .set_registered_tools(Some(normal().with_hooks(h)))
            .unwrap();
        session.turn("go", &mut Model::single(add()), 2).unwrap();
        assert_eq!(seen.load(Ordering::Relaxed), 1)
    }
    #[test]
    fn durable_rewritten_history() {
        let home = Home::new();
        let mut session = home.open();
        session
            .set_registered_tools(Some(normal().with_hooks(changed(json!({"count":5})))))
            .unwrap();
        session.turn("go", &mut Model::single(add()), 2).unwrap();
        drop(session);
        let session = home.open();
        assert_eq!(
            session.agent().history()[1]["tool_calls"][0]["function"],
            add()
        );
        assert_eq!(rows(session.agent())[0]["value"], 5)
    }
    #[test]
    fn durable_edited_response() {
        let home = Home::new();
        let mut s = home.open();
        let h = ToolHooks::default().transform(|_| Some(json!({"ok":true}).to_string()));
        s.set_registered_tools(Some(normal().with_hooks(h)))
            .unwrap();
        s.turn("go", &mut Model::single(add()), 2).unwrap();
        drop(s);
        assert_eq!(rows(home.open().agent())[0], json!({"ok":true}))
    }
    #[test]
    fn no_effect_on_label_lookup() {
        let (n, observe) = counted();
        let h = ToolHooks::default().request(move |c| {
            observe(c);
            RequestEdit::Keep
        });
        let t = normal().with_hooks(h);
        assert_eq!(
            t.labels("tool_call", &envelope("sum_items", json!({"count":1})))
                .len(),
            1
        );
        assert_eq!(n.load(Ordering::Relaxed), 0)
    }
    #[test]
    fn no_effect_on_projection() {
        let home = Home::new();
        let (n, observe) = counted();
        let h = ToolHooks::default().request(move |c| {
            observe(c);
            RequestEdit::Keep
        });
        let mut a = agent(normal().with_hooks(h));
        a.set_result_policy(Some(home.policy("s", Default::default())));
        a.turn("go", &mut Model::single(add()), 2).unwrap();
        a.model_history().unwrap();
        assert_eq!(n.load(Ordering::Relaxed), 1)
    }
    macro_rules! failure_cases{($($name:ident:$tool:literal,$payload:expr,$expected:literal;)+)=>{$(#[test]fn $name(){assert_eq!(result_failed($tool,&$payload.to_string()),$expected)})+}}
    failure_cases! {
    error_text:"web_search","Error: unavailable",true;
    terminal_nonzero:"terminal",json!({"exit_code":1}),true;
    terminal_zero:"terminal",json!({"exit_code":0}),false;
    terminal_error:"terminal",json!({"error":"missing"}),true;
    status_failed:"sum_items",json!({"status":"FAILED"}),true;
    status_ok:"sum_items",json!({"status":"ok"}),false;
    explicit_nonexecution:"sum_items",json!({"executed":false}),true;
    null_error:"sum_items",json!({"error":null}),false;
    empty_error:"sum_items",json!({"error":""}),false;
    false_error:"sum_items",json!({"error":false}),false;
    nested_error:"sum_items",json!({"results":[{"error":"bad"}]}),true;
    normal_result:"sum_items",json!({"value":2}),false;
    }
}

mod accounting {
    use super::*;
    use amateras_agent::tools::calls::{RequestEdit, ToolHooks};
    #[test]
    fn archive_after_repair() {
        let home = Home::new();
        let edits = ToolHooks::default().request(|_| RequestEdit::Replace(json!({"count":2})));
        let mut a = agent(configured(vec![long()], allow()).with_hooks(edits));
        a.set_result_policy(Some(home.policy("s", Default::default())));
        let mut m = Model::single(invoke("sum_items", json!({})));
        a.turn("go", &mut m, 2).unwrap();
        assert_eq!(
            a.history()[1]["tool_calls"][0]["function"],
            invoke("sum_items", json!({}))
        );
        let content = m.requests[1][2]["content"].as_str().unwrap();
        assert!(extract_persisted_path(content).is_some());
        assert!(!content.contains("INTERNAL"));
    }
    #[test]
    fn usage() {
        let a = run(normal(), vec![search(), describe(), add()]);
        let stats = a.tool_search_usage().unwrap();
        assert_eq!(stats.calls, 1);
        assert_eq!(stats.queries, 1);
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.no_hits, 0)
    }
    #[test]
    fn no_telemetry_without_search() {
        assert!(Agent::default().tool_search_usage().is_none());
        assert!(agent(base(vec![sum()], allow(), Default::default()))
            .tool_search_usage()
            .is_none())
    }
    #[test]
    fn unique_hits() {
        let f = function(
            "tool_search",
            json!({"queries":["sum_items","sum_items","ping"]}),
        );
        let a = run(normal(), vec![f]);
        let usage = a.tool_search_usage().unwrap();
        assert_eq!(usage.calls, 1);
        assert_eq!(usage.queries, 3);
        assert_eq!(usage.hits, 1);
        assert_eq!(usage.loaded, 1)
    }
    #[test]
    fn counters_do_not_carry_queries() {
        let f = function("tool_search", json!({"queries":vec!["sensitive";6]}));
        let a = run(normal(), vec![f, search()]);
        let usage = a.tool_search_usage().unwrap();
        assert_eq!(usage.calls, 2);
        assert_eq!(usage.no_hits, 2);
        assert_eq!(usage.refused, 1);
        assert!(!format!("{usage:?}").contains("sensitive"))
    }
    #[test]
    fn invalid_search_not_counted() {
        let a = run(
            normal(),
            vec![function("tool_search", json!({"queries":[]}))],
        );
        assert_eq!(a.tool_search_usage().unwrap().calls, 0)
    }
    #[test]
    fn refused_by_approval_not_counted() {
        let a = run(
            configured(vec![sum()], json!({"sum_items":"allow"})),
            vec![search()],
        );
        assert_eq!(a.tool_search_usage().unwrap().calls, 0)
    }
    #[test]
    fn counters_reset() {
        let mut a = run(normal(), vec![search()]);
        assert_eq!(a.tool_search_usage().unwrap().calls, 1);
        a.turn("next", &mut Model::new(vec![]), 1).unwrap();
        assert_eq!(a.tool_search_usage().unwrap().calls, 0)
    }
}
