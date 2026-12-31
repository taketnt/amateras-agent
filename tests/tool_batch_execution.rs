use amateras_agent::{
    agent::{
        tool_batch_publication::{ConcurrentBatchLanding, PublicationHost, Slot},
        tool_dispatch_helpers::{
            AdmissionPolicy, SERIAL_EXTENDED_DEADLINE, SERIAL_OVERLAPPING_WRITER,
        },
        tool_executor::{
            execute_tool_calls_segmented, execute_with_timeouts, plan_with_timeouts, Admission,
            ExecutionHost, StopReason, Work,
        },
        tool_executor_deadline::ToolTimeouts,
    },
    tools::registry::{Owner, ToolEntry, ToolRegistry},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

fn call(i: usize, name: &str, args: Value) -> Value {
    json!({"type":"function","id":format!("c{i}"),"function":{"name":name,"arguments":args.to_string()}})
}
fn batch(names: &[&str]) -> Vec<Value> {
    names
        .iter()
        .enumerate()
        .map(|(i, n)| call(i, n, json!({})))
        .collect()
}
fn slot(i: usize) -> Slot {
    Slot {
        row: json!({"role":"tool","tool_call_id":format!("c{i}"),"content":format!("raw-{i}")}),
        display: json!(i),
        facts: Value::Null,
        duration: 0.,
        observation: Some(json!(i)),
        subdir_hints: String::new(),
        notices: String::new(),
        blocked: false,
        risk: None,
    }
}
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}
#[derive(Default)]
struct Host {
    registry: ToolRegistry,
    jobs: BTreeMap<usize, Work>,
    admitted: Vec<usize>,
    names: Vec<String>,
    seen: Vec<usize>,
    done: Vec<(usize, bool)>,
    printed: Vec<usize>,
    deadlines: Vec<Option<Instant>>,
    events: Vec<String>,
    stopped: Option<(StopReason, Vec<bool>)>,
    failed_write: Option<usize>,
    writes: usize,
    held: Vec<Vec<usize>>,
    rewrites: Vec<usize>,
    released: usize,
    refuse: Option<usize>,
    fail_admission: Option<usize>,
    fail_observation: Option<usize>,
    fail_sync: bool,
    interrupt: bool,
    interrupt_on_admit: Option<usize>,
    cancelled: usize,
    abandoned: usize,
    image_limit: Option<usize>,
    after_commit: Option<(usize, mpsc::Sender<()>)>,
    on_cancel: Option<mpsc::Sender<()>>,
}
impl AdmissionPolicy for Host {
    fn bridge(&self, args: &Value) -> Option<(String, Value)> {
        Some((args["target"].as_str()?.into(), args["args"].clone()))
    }
}
impl ExecutionHost for Host {
    fn admit(
        &mut self,
        i: usize,
        call: &Value,
        args: &Value,
        deadline: Option<Instant>,
    ) -> Result<Admission, String> {
        assert_eq!(
            &serde_json::from_str::<Value>(call["function"]["arguments"].as_str().unwrap())
                .unwrap(),
            args
        );
        self.events.push(format!("admit{i}"));
        self.admitted.push(i);
        self.names
            .push(call["function"]["name"].as_str().unwrap().into());
        self.deadlines.push(deadline);
        if Some(i) == self.interrupt_on_admit {
            self.interrupt = true
        }
        if Some(i) == self.fail_admission {
            return Err("stop admission".into());
        }
        if Some(i) == self.refuse {
            return Ok(Admission::Refused(Box::new(slot(i))));
        }
        Ok(Admission::Authorized(
            self.jobs
                .remove(&i)
                .unwrap_or_else(|| Box::new(move || slot(i))),
        ))
    }
    fn image_limit(&self) -> Option<usize> {
        self.image_limit
    }
    fn interrupted(&self) -> bool {
        self.interrupt
    }
    fn deadline_registry(&self) -> Option<(&ToolRegistry, &str)> {
        Some((&self.registry, "s"))
    }
    fn stopped(&mut self, reason: StopReason, started: &[bool]) {
        self.stopped = Some((reason, started.to_owned()))
    }
    fn cancel_pending(&mut self) {
        self.cancelled += 1;
        if let Some(tx) = self.on_cancel.take() {
            let _ = tx.send(());
        }
    }
}
impl PublicationHost for Host {
    fn unfinished(&mut self, i: usize, refused: bool) -> Slot {
        let mut s = slot(i);
        s.observation = None;
        let started = self.stopped.as_ref().is_some_and(|(_, v)| v[i]);
        s.row["content"] = json!(if refused { "unsaved" } else { "cancelled" });
        s.row["effect_disposition"] = json!(if started { "unknown" } else { "none" });
        s.blocked = !started;
        s
    }
    fn tag_turn_row(&mut self, row: &mut Value, token: &str) {
        row["turn"] = json!(token)
    }
    fn flush(&mut self, messages: &mut [Value], ahead: &mut [(usize, &mut Value)]) -> bool {
        self.writes += 1;
        self.held.push(ahead.iter().map(|v| v.0).collect());
        if self.failed_write == Some(self.writes) {
            return false;
        }
        for m in messages.iter_mut().filter(|m| m["role"] == "tool") {
            m["_db_persisted"] = json!(true)
        }
        for (_, m) in ahead {
            m["_db_persisted"] = json!(true)
        }
        true
    }
    fn observe(&mut self, i: usize, _: &Slot) -> Result<Option<Value>, &'static str> {
        self.seen.push(i);
        self.events.push(format!("observe{i}"));
        if self.fail_observation == Some(i) {
            return Err("failed");
        }
        Ok(Some(json!(format!("observed-{i}"))))
    }
    fn sync_rewritten(&mut self, row: &Value, _: &Value) -> bool {
        self.rewrites
            .push(row["tool_call_id"].as_str().unwrap()[1..].parse().unwrap());
        !self.fail_sync
    }
    fn release_replaced(&mut self, _: &Value, _: &Value) {
        self.released += 1
    }
    fn emit_complete(&mut self, i: usize, _: &Value, _: Option<&Value>, blocked: bool) {
        self.done.push((i, blocked));
        if let Some((expected, tx)) = &self.after_commit {
            if *expected == i {
                tx.send(()).unwrap()
            }
        }
    }
    fn abandon_gate(&mut self) {
        self.abandoned += 1
    }
    fn print_console(&mut self, i: usize, _: f64, _: &Value) {
        self.printed.push(i)
    }
}
fn run(h: &mut Host, calls: &[Value]) -> Vec<Value> {
    let mut rows = vec![];
    execute_tool_calls_segmented(
        h,
        calls,
        &mut rows,
        root(),
        "turn".into(),
        Some(Duration::from_secs(10)),
    )
    .unwrap();
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["turn"], "turn");
        assert_eq!(row["tool_call_id"], format!("c{i}"));
    }
    assert_eq!(rows.len(), calls.len());
    assert_eq!(h.cancelled, 0);
    rows
}
fn gated_host() -> Host {
    let (tx, rx) = mpsc::channel();
    let mut h = Host {
        after_commit: Some((1, tx)),
        ..Default::default()
    };
    h.jobs.insert(
        0,
        Box::new(move || {
            rx.recv_timeout(Duration::from_secs(5))
                .expect("second outcome must land before first");
            slot(0)
        }),
    );
    h
}
#[test]
fn ahead_is_durable_before_the_gap_closes() {
    let mut h = gated_host();
    let rows = run(&mut h, &batch(&["web_search", "web_extract"]));
    assert_eq!(h.held, [vec![1], vec![1]]);
    assert_eq!(h.done, [(1, false), (0, false)]);
    assert_eq!(h.seen, [0, 1]);
    assert_eq!(h.printed, [0, 1]);
    assert_eq!(h.rewrites, [1]);
    assert_eq!(h.released, 2);
    assert_eq!(rows[1]["content"], "observed-1")
}
#[test]
fn failed_rewrite_keeps_durable_copy() {
    let mut h = gated_host();
    h.fail_sync = true;
    let rows = run(&mut h, &batch(&["web_search", "web_extract"]));
    assert_eq!(rows[1]["content"], "raw-1");
    assert_eq!(h.released, 1)
}
#[test]
fn observation_precedes_next_segment() {
    let mut h = Host::default();
    run(
        &mut h,
        &batch(&[
            "web_search",
            "web_extract",
            "terminal",
            "todo",
            "web_search",
            "session_search",
        ]),
    );
    assert_eq!(
        h.events,
        [
            "admit0", "admit1", "observe0", "observe1", "admit2", "observe2", "admit3", "observe3",
            "admit4", "admit5", "observe4", "observe5"
        ]
    );
    assert_eq!(h.printed, [0, 1, 2, 3, 4, 5])
}
#[test]
fn invalid_arguments_do_not_discard_valid_siblings() {
    for invalid in [
        json!("["),
        Value::Null,
        json!("true"),
        json!("[]"),
        json!({}),
    ] {
        let mut calls = batch(&["web_search", "read_file", "terminal"]);
        calls[1]["function"]["arguments"] = invalid;
        let mut h = Host::default();
        let rows = run(&mut h, &calls);
        assert_eq!(h.admitted, [0, 2]);
        assert_eq!(h.seen, [0, 2]);
        assert_eq!(h.done, [(0, false), (1, true), (2, false)]);
        assert_eq!(rows[1]["effect_disposition"], "none");
        let body: Value = serde_json::from_str(rows[1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(body["executed"], false)
    }
}
#[test]
fn refused_sibling_is_never_marked_as_executed() {
    let mut h = Host {
        refuse: Some(1),
        ..Default::default()
    };
    let rows = run(&mut h, &batch(&["web_search", "web_extract", "terminal"]));
    assert!(h.done.contains(&(1, true)));
    assert_eq!(rows[1]["effect_disposition"], "none")
}
#[test]
fn validation_precedes_dispatch() {
    for calls in [
        vec![call(0, "x", json!({})); 2],
        batch(&["run"; 33]),
        vec![json!({"type":"function"})],
    ] {
        let mut h = Host::default();
        let mut rows = vec![];
        assert!(execute_tool_calls_segmented(
            &mut h,
            &calls,
            &mut rows,
            root(),
            "turn".into(),
            None
        )
        .is_err());
        assert!(rows.is_empty() && h.admitted.is_empty() && h.stopped.is_none())
    }
}
#[test]
fn registration_raises_whole_group_deadline() {
    let mut h = Host::default();
    let mut e = ToolEntry::new("web_extract", "tool", json!({}), Owner::Builtin, |_| {
        String::new()
    });
    e.deadline_floor = Some(Arc::new(|args| {
        Duration::from_secs(args["wait"].as_u64().unwrap())
    }));
    h.registry.register(Some("s"), e, false).unwrap();
    let calls = [
        call(0, "web_search", json!({})),
        call(1, "web_extract", json!({"wait":40})),
    ];
    let before = Instant::now();
    run(&mut h, &calls);
    assert_eq!(h.deadlines[0], h.deadlines[1]);
    assert!(h.deadlines[0].unwrap() >= before + Duration::from_secs(45))
}
#[test]
fn transport_override_serializes_and_raises_deadline() {
    let mut h = Host::default();
    let mut e = ToolEntry::new("web_search", "tool", json!({}), Owner::Builtin, |_| {
        String::new()
    });
    e.execution_timeout = Some(Duration::from_secs(90));
    h.registry.register(None, e, false).unwrap();
    let calls = batch(&["web_search", "web_extract"]);
    let plan = plan_with_timeouts(
        &calls,
        root(),
        &h,
        ToolTimeouts::uniform(Some(Duration::from_secs(10))),
    );
    assert_eq!(plan.trace[&0]["reason"], SERIAL_EXTENDED_DEADLINE);
    let before = Instant::now();
    run(&mut h, &calls);
    assert!(h.deadlines[0].unwrap() >= before + Duration::from_secs(90));
    assert!(h.deadlines[0] > h.deadlines[1])
}
#[test]
fn bridge_uses_inner_budget_but_authorizes_original() {
    let mut h = Host::default();
    let mut e = ToolEntry::new("web_search", "tool", json!({}), Owner::Builtin, |_| {
        String::new()
    });
    e.deadline_floor = Some(Arc::new(|v| {
        Duration::from_secs(v["wait"].as_u64().unwrap())
    }));
    h.registry.register(None, e, false).unwrap();
    let before = Instant::now();
    run(
        &mut h,
        &[
            call(
                0,
                "tool_call",
                json!({"target":"web_search","args":{"wait":80}}),
            ),
            call(1, "web_extract", json!({})),
        ],
    );
    assert_eq!(h.names, ["tool_call", "web_extract"]);
    assert!(h.deadlines[0].unwrap() >= before + Duration::from_secs(85));
    assert_eq!(h.deadlines[0], h.deadlines[1])
}
#[test]
fn compound_search_reserves_literal_and_possible_parts() {
    for (query, write) in [
        ("src, test data", "test data/main"),
        ("src docs", "docs/a"),
        ("a b", "a b/file"),
        ("a, b", "a/x"),
    ] {
        let calls = [
            call(0, "search_files", json!({"path":query})),
            call(1, "write_file", json!({"path":write})),
        ];
        let p = plan_with_timeouts(&calls, root(), &Host::default(), ToolTimeouts::default());
        assert_eq!(p.trace[&1]["reason"], SERIAL_OVERLAPPING_WRITER);
        assert_eq!(p.trace[&1]["waits_for"], 0);
        assert!(!p.trace[&1].to_string().contains(write))
    }
}

fn stopped(
    h: &mut Host,
    calls: &[Value],
    timeout: Option<Duration>,
    reason: StopReason,
) -> Vec<Value> {
    let mut rows = vec![];
    execute_tool_calls_segmented(h, calls, &mut rows, root(), "end".into(), timeout).unwrap_err();
    assert_eq!(h.stopped.as_ref().unwrap().0, reason);
    assert_eq!(h.cancelled, 1);
    assert_eq!(rows.len(), calls.len());
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["tool_call_id"], format!("c{i}"))
    }
    rows
}
#[test]
fn failure_to_flush_stops_before_next_segment() {
    let mut h = Host {
        failed_write: Some(1),
        ..Default::default()
    };
    let rows = stopped(
        &mut h,
        &batch(&["terminal", "terminal"]),
        None,
        StopReason::Persistence,
    );
    assert_eq!(h.admitted, [0]);
    assert_eq!(h.abandoned, 1);
    assert_eq!(h.writes, 1);
    assert!(h.done.is_empty());
    assert_eq!(rows[1]["content"], "unsaved")
}
#[test]
fn failure_to_observe_prevents_further_admission() {
    let mut h = Host {
        fail_observation: Some(0),
        ..Default::default()
    };
    let rows = stopped(
        &mut h,
        &batch(&["terminal", "web_search"]),
        None,
        StopReason::Persistence,
    );
    assert_eq!(h.admitted, [0]);
    assert_eq!(rows[0]["content"], "raw-0");
    assert_eq!(h.writes, 0)
}
#[test]
fn interruption_before_first_call_has_no_effects() {
    let mut h = Host {
        interrupt: true,
        ..Default::default()
    };
    let rows = stopped(
        &mut h,
        &batch(&["terminal", "web_search"]),
        None,
        StopReason::Interrupted,
    );
    assert!(h.admitted.is_empty());
    assert!(rows.iter().all(|r| r["effect_disposition"] == "none"));
    assert_eq!(h.writes, 2);
    assert_eq!(h.abandoned, 0)
}
#[test]
fn interrupted_after_authorization_never_starts_work() {
    let mut h = Host {
        interrupt_on_admit: Some(1),
        ..Default::default()
    };
    let rows = stopped(
        &mut h,
        &batch(&["terminal", "terminal", "web_search"]),
        None,
        StopReason::Interrupted,
    );
    assert_eq!(h.stopped.unwrap().1, [true, false, false]);
    assert_eq!(rows[0]["content"], "observed-0");
    assert_eq!(rows[1]["effect_disposition"], "none")
}
#[test]
fn empty_deadline_and_overflow_are_not_unbounded() {
    for duration in [Duration::ZERO, Duration::MAX] {
        let mut h = Host::default();
        let rows = stopped(
            &mut h,
            &batch(&["terminal"]),
            Some(duration),
            StopReason::Deadline,
        );
        assert!(h.admitted.is_empty());
        assert_eq!(rows[0]["effect_disposition"], "none")
    }
}
#[test]
fn interrupted_worker_cannot_publish_after_return() {
    let (tx, rx) = mpsc::channel();
    let (released, done) = mpsc::channel();
    let mut h = Host {
        on_cancel: Some(tx),
        fail_admission: Some(1),
        ..Default::default()
    };
    h.jobs.insert(
        0,
        Box::new(move || {
            let _ = rx.recv_timeout(Duration::from_secs(5));
            let _ = released.send(());
            slot(0)
        }),
    );
    let rows = stopped(
        &mut h,
        &batch(&["web_search", "web_extract", "terminal"]),
        None,
        StopReason::Admission,
    );
    assert_eq!(h.stopped.unwrap().1, [true, false, false]);
    // The worker either saw cancellation at startup or received the signal.
    assert!(!matches!(
        done.recv_timeout(Duration::from_secs(5)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert_eq!(rows[0]["effect_disposition"], "unknown");
    assert_eq!(rows[0]["content"], "cancelled");
    assert_eq!(rows[1]["effect_disposition"], "none");
    assert!(h.seen.is_empty())
}
#[test]
fn worker_panic_does_not_dispatch_the_next_group() {
    let mut h = Host::default();
    h.jobs.insert(0, Box::new(|| panic!("worker failed")));
    let rows = stopped(
        &mut h,
        &batch(&["terminal", "web_extract"]),
        None,
        StopReason::Worker,
    );
    assert_eq!(h.admitted, [0]);
    assert_eq!(rows[0]["effect_disposition"], "unknown");
    assert_eq!(rows[1]["effect_disposition"], "none")
}
#[test]
fn serial_deadline_is_rearmed_and_interactive_wait_is_exempt() {
    let mut h = Host::default();
    run(
        &mut h,
        &batch(&["terminal", "clarify", "terminal", "delegate_task"]),
    );
    assert!(h.deadlines[2].unwrap() > h.deadlines[0].unwrap());
    assert_eq!(h.deadlines[1], None);
    assert_eq!(h.deadlines[3], None)
}
#[test]
fn one_image_worker_limits_bridged_group_without_forcing_early_observation() {
    let mut h = Host {
        image_limit: Some(1),
        ..Default::default()
    };
    let calls = [
        call(0, "tool_call", json!({"target":"image_generate","args":{}})),
        call(1, "web_extract", json!({})),
        call(2, "web_search", json!({})),
    ];
    run(&mut h, &calls);
    assert_eq!(h.held.first(), Some(&vec![0]));
    assert_eq!(h.held[1], vec![0, 1]);
    assert_eq!(
        h.events,
        ["admit0", "admit1", "admit2", "observe0", "observe1", "observe2"]
    );
    assert_eq!(h.rewrites, [0, 1])
}
#[test]
fn segmentation_honors_separate_timeouts_and_preserves_prior_history() {
    let mut h = Host::default();
    let mut rows = vec![json!({"role":"user","content":"keep"})];
    let cfg = json!({"timeouts":{"tools":{"concurrent_batch":0,"sequential_call":120}}});
    let calls = batch(&["web_search", "web_extract", "terminal"]);
    execute_with_timeouts(
        &mut h,
        &calls,
        &mut rows,
        root(),
        "t".into(),
        ToolTimeouts::from_config(&cfg, None),
    )
    .unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["content"], "keep");
    assert_eq!(h.deadlines[0], None);
    assert_eq!(h.deadlines[1], None);
    assert!(h.deadlines[2].is_some())
}
#[test]
fn standalone_publication_is_idempotent() {
    let mut landing = ConcurrentBatchLanding::new(2, "t".into());
    let mut h = Host::default();
    let mut rows = vec![];
    let mut slots = [None, Some(slot(1))];
    landing.on_progress(&mut h, &mut rows, &[false, true], &mut slots);
    assert!(rows.is_empty());
    slots[0] = Some(slot(0));
    landing.on_progress(&mut h, &mut rows, &[true, true], &mut slots);
    assert!(landing.finish(&mut h, &mut rows, &mut slots));
    assert!(landing.finish(&mut h, &mut rows, &mut slots));
    landing.abandon(&mut h, &mut rows, &mut slots);
    assert_eq!(h.printed, [0, 1]);
    assert_eq!(h.seen, [0, 1]);
    assert_eq!(h.writes, 2);
    assert_eq!(rows.len(), 2)
}
#[test]
fn malformed_slot_never_reaches_tag_or_flush() {
    let mut h = Host::default();
    let mut landing = ConcurrentBatchLanding::new(1, "t".into());
    let mut rows = vec![];
    let mut bad = slot(0);
    bad.row = Value::Null;
    let mut slots = [Some(bad)];
    assert!(!landing.finish(&mut h, &mut rows, &mut slots));
    assert_eq!(h.writes, 0);
    assert_eq!(h.abandoned, 1);
    assert!(h.seen.is_empty())
}

#[test]
fn boundary_wrong_call_id_never_reaches_history() {
    let mut h = Host::default();
    h.jobs.insert(0, Box::new(|| slot(1)));
    let rows = stopped(
        &mut h,
        &batch(&["terminal", "terminal"]),
        None,
        StopReason::Worker,
    );
    assert_eq!(h.admitted, [0]);
    assert_eq!(rows[0]["content"], "cancelled");
    assert!(h.seen.is_empty());
}
#[test]
fn boundary_valid_wire_id_can_have_provider_suffix() {
    let mut calls = batch(&["terminal"]);
    calls[0]["id"] = json!("c0|internal");
    let rows = run(&mut Host::default(), &calls);
    assert_eq!(rows[0]["content"], "observed-0");
}
#[test]
fn boundary_patch_envelope_reserves_both_move_paths() {
    let patch="*** Begin Patch\n*** Move File: project/from -> project/to\n*** Add File: other\n+ok\n*** End Patch";
    for path in ["project/from", "project/to", "other", "unrelated"] {
        let calls = [
            call(0, "patch", json!({"patch":patch})),
            call(1, "read_file", json!({"path":path})),
        ];
        let plan = plan_with_timeouts(&calls, root(), &Host::default(), ToolTimeouts::default());
        if path == "unrelated" {
            assert!(plan.segments[0].parallel)
        } else {
            assert_eq!(plan.trace[&1]["reason"], SERIAL_OVERLAPPING_WRITER)
        }
    }
}
#[test]
fn boundary_image_limits_and_defaults() {
    use amateras_agent::agent::tool_executor::{image_parallel_limit, max_workers_for_tool_batch};
    for (value, want) in [
        (json!(0), 1),
        (json!(-20), 1),
        (json!(" 3 "), 3),
        (json!(123), 8),
        (json!("x"), 4),
        (Value::Null, 4),
    ] {
        let n = image_parallel_limit(&json!({"image_gen":{"max_parallel_requests":value}}));
        assert_eq!(n, want);
        assert_eq!(
            max_workers_for_tool_batch(&batch(&["image_generate"; 10]), Some(n)),
            want
        );
    }
    assert_eq!(max_workers_for_tool_batch(&[], Some(9)), 0);
    assert_eq!(
        max_workers_for_tool_batch(&batch(&["web_search"; 10]), Some(1)),
        8
    )
}
#[test]
fn boundary_waiting_worker_is_cancelled_on_deadline() {
    let (tx, rx) = mpsc::channel();
    let mut h = Host {
        on_cancel: Some(tx),
        ..Default::default()
    };
    h.jobs.insert(
        0,
        Box::new(move || {
            let _ = rx.recv_timeout(Duration::from_secs(5));
            slot(0)
        }),
    );
    let rows = stopped(
        &mut h,
        &batch(&["terminal", "terminal"]),
        Some(Duration::from_millis(100)),
        StopReason::Deadline,
    );
    assert_eq!(h.admitted, [0]);
    assert_eq!(rows[0]["effect_disposition"], "unknown");
    assert_eq!(rows[1]["effect_disposition"], "none");
    assert!(h.seen.is_empty())
}
