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
