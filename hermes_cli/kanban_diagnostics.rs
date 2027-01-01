//! Board diagnostics are observations and suggestions only. No command is executed.
use super::{kanban_db_schedule::parse_until_iso, kanban_owner_recovery::RecoveryHost};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const SEVERITY_ORDER: &[&str] = &["warning", "error", "critical"];
fn rank(s: &str) -> Option<usize> {
    SEVERITY_ORDER.iter().position(|x| *x == s)
}
pub fn severity_at_or_above(severity: Option<&str>, threshold: Option<&str>) -> bool {
    let Some(t) = threshold else { return true };
    matches!((severity.and_then(rank),rank(t)),(Some(s),Some(t)) if s>=t)
}
#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticAction {
    pub kind: &'static str,
    pub label: String,
    pub payload: Value,
    pub suggested: bool,
}
impl DiagnosticAction {
    pub fn to_dict(&self) -> Value {
        json!({"kind":self.kind,"label":self.label,"payload":self.payload,"suggested":self.suggested})
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub kind: &'static str,
    pub severity: &'static str,
    pub title: String,
    pub detail: String,
    pub actions: Vec<DiagnosticAction>,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub count: i64,
    pub run_id: Option<i64>,
    pub data: Value,
}
impl Diagnostic {
    pub fn to_dict(&self) -> Value {
        json!({"kind":self.kind,"severity":self.severity,"title":self.title,"detail":self.detail,
            "actions":self.actions.iter().map(DiagnosticAction::to_dict).collect::<Vec<_>>(),
            "first_seen_at":self.first_seen_at,"last_seen_at":self.last_seen_at,"count":self.count,"run_id":self.run_id,"data":self.data})
    }
}
fn action(kind: &'static str, label: &str, payload: Value, suggested: bool) -> DiagnosticAction {
    DiagnosticAction {
        kind,
        label: label.into(),
        payload,
        suggested,
    }
}
fn cli(label: &str, command: &str, suggested: bool) -> DiagnosticAction {
    action("cli_hint", label, json!({"command":command}), suggested)
}
fn log(id: &str) -> DiagnosticAction {
    let cmd = format!("amateras kanban log {id}");
    cli(&format!("Check logs: {cmd}"), &cmd, true)
}
fn recovery(running: bool) -> Vec<DiagnosticAction> {
    let mut a = Vec::new();
    if running {
        a.push(action("reclaim", "Reclaim task", json!({}), false));
    }
    a.push(action(
        "reassign",
        "Reassign to different profile",
        json!({"reclaim_first":running}),
        false,
    ));
    a
}
fn diag(
    kind: &'static str,
    severity: &'static str,
    title: impl Into<String>,
    detail: impl Into<String>,
    actions: Vec<DiagnosticAction>,
    span: (i64, i64, i64),
    data: Value,
) -> Diagnostic {
    let (first_seen_at, last_seen_at, count) = span;
    Diagnostic {
        kind,
        severity,
        title: title.into(),
        detail: detail.into(),
        actions,
        first_seen_at,
        last_seen_at,
        count,
        run_id: None,
        data,
    }
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn num(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().map(|x| x as i64))
        .or_else(|| s(v).trim().parse().ok())
}
fn epoch(v: &Value) -> Option<i64> {
    num(v).or_else(|| parse_until_iso(s(v).trim()))
}
fn pos(v: &Value, default: i64) -> i64 {
    num(v).filter(|&x| x > 0).unwrap_or(default)
}
fn float(v: &Value, d: f64) -> f64 {
    v.as_f64()
        .or_else(|| s(v).parse().ok())
        .filter(|x| x.is_finite())
        .unwrap_or(d)
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn ts(v: &Value) -> i64 {
    num(&v["created_at"]).unwrap_or(0)
}
fn or(v: i64, d: i64) -> i64 {
    if v == 0 {
        d
    } else {
        v
    }
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(x) => *x,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(x) => !x.is_empty(),
        Value::Object(x) => !x.is_empty(),
        Value::Array(x) => !x.is_empty(),
    }
}
fn first<'a>(v: &'a Value, a: &str, b: &str) -> &'a Value {
    if v[a].is_null() {
        &v[b]
    } else {
        &v[a]
    }
}
fn payload(ev: &Value) -> Value {
    let p = &ev["payload"];
    if p.is_object() {
        p.clone()
    } else {
        serde_json::from_str(s(p)).unwrap_or_default()
    }
}
fn latest(events: &[Value], kinds: &[&str]) -> i64 {
    events
        .iter()
        .filter(|e| kinds.contains(&s(&e["kind"])))
        .map(ts)
        .max()
        .unwrap_or(0)
        .max(0)
}
fn age(x: i64) -> String {
    if x >= 3600 {
        format!("{:.1}h", x as f64 / 3600.)
    } else {
        format!("{}m", x / 60)
    }
}
fn level(x: i64, threshold: f64) -> &'static str {
    if x as f64 >= 6. * threshold {
        "critical"
    } else if x as f64 >= 2. * threshold {
        "error"
    } else {
        "warning"
    }
}
fn explicit(v: &Value) -> bool {
    let p = s(&v["provider"]).trim();
    (!p.is_empty() && !p.eq_ignore_ascii_case("auto"))
        || ["model", "base_url", "api_key"]
            .iter()
            .any(|&k| !s(&v[k]).trim().is_empty())
}
pub fn triage_aux_status(cfg: &Value) -> Option<Value> {
    if cfg["triage_aux_status"].is_object() {
        return Some(cfg["triage_aux_status"].clone());
    }
    let aux = &cfg["auxiliary"];
    let k = &cfg["kanban"];
    let m = &cfg["model"];
    if !aux.is_object() && k.as_object().is_none_or(|x| x.is_empty()) && cfg.get("model").is_none()
    {
        return None;
    }
    let visible = if m.is_object() {
        !s(&m["provider"]).trim().is_empty()
            && ["default", "model", "name"]
                .iter()
                .find_map(|&x| truth(&m[x]).then(|| !s(&m[x]).trim().is_empty()))
                .unwrap_or(false)
    } else {
        !s(m).trim().is_empty()
    };
    Some(
        json!({"auto_decompose":k.get("auto_decompose").is_none_or(truth),"decomposer_explicit":explicit(&aux["kanban_decomposer"]),
        "specifier_explicit":explicit(&aux["triage_specifier"]),"main_model_visible":visible}),
    )
}
fn threshold(c: &Value) -> bool {
    c.get("failure_threshold").is_some() || c.get("spawn_failure_threshold").is_some()
}
pub fn config_from_kanban_config(k: &Value) -> Value {
    let mut cfg = Value::Object(k["diagnostics"].as_object().cloned().unwrap_or_default());
    if cfg.get("failure_limit").is_none() {
        cfg["failure_limit"] = k.get("failure_limit").cloned().unwrap_or(json!(2));
    }
    if !threshold(&cfg) {
        cfg["failure_threshold"] = cfg["failure_limit"].clone();
    }
    cfg
}
pub fn config_from_runtime_config(raw: &Value) -> Value {
    let mut cfg = json!({});
    if raw["kanban"].is_object() {
        cfg = config_from_kanban_config(&raw["kanban"]);
        cfg["kanban"] = raw["kanban"].clone();
    }
    if let Some(status) = triage_aux_status(raw) {
        cfg["triage_aux_status"] = status;
    }
    cfg
}
fn triage(id: &str, now: i64, cfg: &Value) -> Option<Diagnostic> {
    let x = triage_aux_status(cfg)?;
    let auto = truth(&x["auto_decompose"]);
    let d = "auxiliary.kanban_decomposer";
    let p = "auxiliary.triage_specifier";
    let (primary, fallback, desc, enabled, other, detail_path) = if auto {
        (d,p,"decomposer","decomposer_explicit","specifier_explicit","Auto-decompose is on, so the dispatcher needs auxiliary.kanban_decomposer (with auxiliary.triage_specifier as a fallback for non-fan-out tasks).")
    } else {
        (p,d,"specifier","specifier_explicit","decomposer_explicit","Auto-decompose is off, so triage tasks need amateras kanban specify, which uses auxiliary.triage_specifier.")
    };
    if truth(&x[enabled]) || truth(&x["main_model_visible"]) {
        return None;
    }
    let id = if id.is_empty() { "<task_id>" } else { id };
    let mut actions = vec![cli(
        &format!("Configure {primary}"),
        &format!("amateras config set {primary}.provider auto"),
        true,
    )];
    if !truth(&x[other]) {
        actions.push(cli(
            &format!("Or configure fallback {fallback}"),
            &format!("amateras config set {fallback}.provider auto"),
            false,
        ));
    }
    if !auto {
        let cmd = format!("amateras kanban specify {id}");
        actions.push(cli(&format!("Specify manually: {cmd}"), &cmd, false));
    }
    Some(diag("triage_aux_unavailable","warning",format!("Triage {desc} has no usable model"),format!("This task is still in triage and no working auxiliary model is visible to the dispatcher. {detail_path} The default slot uses `provider: auto` which falls back to the main model, but no main model is configured either. Configure the slot directly or set a main model so the auto fallback can take over."),actions,(now,now,1),
        json!({"task_id":id,"auto_decompose":auto,"primary_slot":primary,"main_model_visible":false})))
}
fn phantom(events: &[Value], running: bool, cards: bool) -> Option<Diagnostic> {
    let (event, key, out, kind, severity, title, detail) = if cards {
        ("completion_blocked_hallucination","phantom_cards","phantom_ids","hallucinated_cards","error","Worker claimed cards that don't exist","The completing worker declared created_cards that either didn't exist or weren't created by its profile. The completion was blocked and the task stayed in its prior state. Usually means the worker hallucinated ids instead of capturing return values from kanban_create.")
    } else {
        ("suspected_hallucinated_references","phantom_refs","phantom_refs","prose_phantom_refs","warning","Completion summary references unknown task ids","The completion summary mentions task ids that don't resolve in this board's database. The completion itself succeeded, but downstream consumers parsing the summary may be pointed at cards that never existed.")
    };
    let start = events
        .iter()
        .rposition(|e| matches!(s(&e["kind"]), "edited" | "completed"))
        .map_or(0, |p| p + 1);
    let hits: Vec<_> = events[start..]
        .iter()
        .filter(|e| e["kind"] == event)
        .collect();
    let first = ts(hits.first()?);
    let last = ts(hits.last()?);
    let mut ids = Vec::new();
    for e in &hits {
        for id in array(&payload(e)[key]) {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
    }
    let mut actions = recovery(running);
    if cards {
        actions.insert(
            0,
            action(
                "comment",
                "Add a comment explaining what to do",
                json!({}),
                false,
            ),
        );
    }
    Some(diag(
        kind,
        severity,
        title,
        detail,
        actions,
        (first, last, hits.len() as i64),
        json!({(out):ids}),
    ))
}

fn snippet(v: &Value) -> (String, String) {
    let text = s(v).trim();
    let mut body: String = text.chars().take(500).collect();
    if text.chars().nth(500).is_some() {
        body.push('…');
    }
    let head = body
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(160)
        .collect();
    (body, head)
}
fn failures(
    task: &Value,
    events: &[Value],
    runs: &[Value],
    now: i64,
    cfg: &Value,
    out: &mut Vec<Diagnostic>,
) {
    let id = s(&task["id"]);
    let assignee = s(&task["assignee"]);
    let threshold = pos(&cfg["failure_threshold"], 3);
    let limit = pos(&cfg["failure_limit"], threshold);
    let count = num(first(task, "consecutive_failures", "spawn_failures")).unwrap_or_default();
    let terminal = events
        .iter()
        .rev()
        .find_map(|e| match s(&e["kind"]) {
            "gave_up" => Some(truth(&payload(e)["terminal_provider"])),
            "unblocked" | "promoted" | "completed" | "claimed" => Some(false),
            _ => None,
        })
        .unwrap_or(false);
    let mut runs: Vec<_> = runs.iter().collect();
    runs.sort_by_key(|v| num(&v["id"]).unwrap_or_default());
    runs.reverse();
    if count >= threshold || terminal {
        let outcome = runs
            .iter()
            .map(|r| s(&r["outcome"]))
            .find(|x| matches!(*x, "spawn_failed" | "timed_out" | "crashed"));
        let label = match outcome {
            Some("spawn_failed") => "spawn",
            Some("timed_out") => "timeout",
            Some("crashed") => "crash",
            _ => "failure",
        };
        let mut actions = Vec::new();
        if outcome == Some("spawn_failed") && !assignee.is_empty() && assignee != "default" {
            let doctor = format!("amateras -p {assignee} doctor");
            let auth = format!("amateras -p {assignee} auth");
            actions.push(cli(&format!("Verify profile: {doctor}"), &doctor, true));
            actions.push(cli(&format!("Fix profile auth: {auth}"), &auth, false));
        } else if matches!(outcome, Some("timed_out" | "crashed")) && !id.is_empty() {
            actions.push(log(id));
        }
        actions.extend(recovery(false));
        let err = first(task, "last_failure_error", "last_spawn_error");
        let (body, head) = snippet(err);
        let (title, detail) = if terminal {
            ("Provider rejected this profile's credential or model — blocked after one attempt".into(),
            format!("The worker's provider call failed with an error a retry cannot fix (revoked or invalid API key, model not found), so the dispatcher blocked the task instead of spending the {limit}-attempt retry budget on it. Full last error:\n\n{body}\n\nFix the assignee profile's provider credentials/model, then unblock the task."))
        } else if !body.is_empty() {
            (format!("Agent {label} x{count}: {head}"),format!("This task has failed {count} times in a row (most recent: {label}). Full last error:\n\n{body}\n\nThe dispatcher circuit breaker is configured for {limit} consecutive non-success attempts. Fix the root cause and reclaim or unblock the task to retry."))
        } else {
            (format!("Agent {label} x{count} (no error recorded)"),format!("This task has failed {count} times in a row (most recent: {label}) but no error text was captured. Check the suggested command or the worker log."))
        };
        let severity = if count >= threshold.saturating_mul(2) {
            "critical"
        } else {
            "error"
        };
        out.push(diag("repeated_failures",severity,title,detail,actions,(now,now,count),
            json!({"consecutive_failures":count,"most_recent_outcome":outcome,"last_error":err,"failure_threshold":threshold,"failure_limit":limit})));
    }
    if num(&task["consecutive_failures"]).unwrap_or(0) >= threshold {
        return;
    }
    let threshold = pos(&cfg["crash_threshold"], 2);
    let mut count = 0i64;
    let mut err = &Value::Null;
    for r in runs {
        match s(&r["outcome"]) {
            "crashed" => {
                count += 1;
                if err.is_null() {
                    err = &r["error"];
                }
            }
            "completed" | "reclaimed" => break,
            _ => {}
        }
    }
    if count < threshold {
        return;
    }
    let mut actions = recovery(false);
    if !id.is_empty() {
        actions.insert(0, log(id));
    }
    let (body, head) = snippet(err);
    let (title, detail) = if body.is_empty() {
        (format!("Agent crashed {count}x (no error recorded)"),format!("The last {count} runs ended with outcome=crashed but no error text was captured. Check the worker log for more."))
    } else {
        (
            format!("Agent crashed {count}x: {head}"),
            format!("The last {count} runs ended with outcome=crashed. Full last error:\n\n{body}"),
        )
    };
    let severity = if count >= threshold.saturating_mul(2) {
        "critical"
    } else {
        "error"
    };
    out.push(diag(
        "repeated_crashes",
        severity,
        title,
        detail,
        actions,
        (now, now, count),
        json!({"consecutive_crashes":count,"last_error":err}),
    ));
}
fn graph_rule(task: &Value, events: &[Value], now: i64, g: &Value) -> Option<Diagnostic> {
    let id = s(&task["id"]);
    if task["status"] == "blocked" {
        let block = events.iter().rev().find(|e| e["kind"] == "blocked")?;
        let p = payload(block);
        let reason = s(&p["reason"]).trim();
        if !reason.to_ascii_lowercase().starts_with("review-required:") {
            return None;
        }
        let waiting: Vec<_> = array(&g["children"])
            .iter()
            .filter(|x| x["status"] == "todo")
            .collect();
        if waiting.is_empty() {
            return None;
        }
        let ids: Vec<_> = waiting
            .iter()
            .map(|x| s(&x["id"]))
            .filter(|i| !i.is_empty())
            .collect();
        let mut a = Vec::new();
        if !id.is_empty() {
            a.push(cli(
                "Complete the finished implementation phase",
                &format!("amateras kanban complete {id}"),
                true,
            ));
            if let Some(c) = ids.first() {
                a.push(cli(
                    "Or unlink the incorrectly gated reviewer",
                    &format!("amateras kanban unlink {id} {c}"),
                    false,
                ));
            }
        }
        let t = or(ts(block), now);
        return Some(diag("review_dependency_deadlock","error",format!("Review handoff blocks {} dependent task(s)",ids.len()),"This implementation is sticky-blocked for review while its downstream task(s) require the implementation to be done or archived before they can run. Complete the finished phase, unlink the incorrect dependency, or migrate this workflow to the first-class review lifecycle.",
            a,(t,t,ids.len() as i64),json!({"blocked_parent_id":id,"waiting_child_ids":ids,"block_reason":reason})));
    }
    if task["status"] != "running" {
        return None;
    }
    let parents: Vec<_> = array(&g["parents"])
        .iter()
        .filter(|x| truth(&x["id"]) && !matches!(s(&x["status"]), "done" | "archived"))
        .map(|x| json!({"id":x["id"],"status":x["status"]}))
        .collect();
    let parent = s(&parents.first()?["id"]);
    let actions = vec![cli(
        "Unlink the parent that should not gate this run",
        &format!("amateras kanban unlink {parent} {id}"),
        false,
    )];
    Some(diag("running_with_open_parents","warning",format!("Running while {} parent(s) are not done",parents.len()),"This card is running concurrently with a parent it declares a dependency on, so the parent's work is not serialised ahead of it and completion will be refused until every parent is done or archived. Finish the parent, or unlink the edge if it was never meant to gate this run.",actions,(
        or(num(&task["started_at"]).unwrap_or(0),now),now,parents.len() as i64),json!({"open_parents":parents})))
}
fn stale(
    task: &Value,
    events: &[Value],
    now: i64,
    cfg: &Value,
    host: &dyn RecoveryHost,
) -> Option<Diagnostic> {
    let grace = float(&cfg["stale_running_grace_seconds"], 3600.);
    let expires = epoch(&task["claim_expires"])?;
    let secs = now.saturating_sub(expires);
    if (secs as f64) < grace
        || host.host_prefix().is_empty()
        || !s(&task["claim_lock"]).starts_with(host.host_prefix())
    {
        return None;
    }
    let hb = epoch(&task["last_heartbeat_at"]);
    if hb.is_some_and(|t| now.saturating_sub(t) <= 3600) {
        return None;
    }
    let mut pids = BTreeSet::new();
    let mut dead = |pid: &Value, started: &Value| -> Option<()> {
        if !truth(pid) {
            return Some(());
        }
        let p = num(pid)?;
        if p <= 0 || host.worker_alive(p, (!started.is_null()).then_some(started)) != Some(false) {
            return None;
        }
        pids.insert(p);
        Some(())
    };
    dead(&task["worker_pid"], &task["worker_started_at"])?;
    for ev in events {
        if !task["current_run_id"].is_null() && task["current_run_id"] != ev["run_id"] {
            continue;
        }
        if matches!(s(&ev["kind"]), "spawned" | "worker_bound") {
            let v = payload(ev);
            dead(&v["pid"], &v["started_at"])?;
        }
    }
    let pid_list = if pids.is_empty() {
        "none".into()
    } else {
        pids.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let id = s(&task["id"]);
    let age_str = age(secs);
    let a = vec![
        action("reclaim", "Reclaim the dead claim", json!({}), true),
        cli(
            "Reclaim from the CLI",
            &format!("amateras kanban reclaim {id}"),
            false,
        ),
    ];
    Some(diag("stale_running",level(secs,grace),format!("Running {age_str} past its expired claim with no live worker"),format!("Nothing is executing this card and nothing has reclaimed it: the claim expired {age_str} ago, no heartbeat arrived inside the last hour, and no pid recorded for the run ({pid_list}) is alive. The dispatcher declines a reclaim when the run's owner receipt never resolved, so the card can hold its profile's worker slot indefinitely while every card queued behind it stays deferred. Check the card's log, then reclaim it."),
        a,(expires,expires,1),json!({"claim_expires":expires,"expired_seconds":secs,"recorded_pids":pids,"last_heartbeat_at":hb,"grace_seconds":grace as i64})))
}
fn timed(task: &Value, events: &[Value], now: i64, cfg: &Value, out: &mut Vec<Diagnostic>) {
    let id = s(&task["id"]);
    if task["status"] == "blocked" {
        let t = latest(events, &["blocked"]);
        let h = now.saturating_sub(t) as f64 / 3600.;
        if t != 0
            && h >= float(&cfg["blocked_stale_hours"], 24.)
            && latest(events, &["commented", "unblocked"]) <= t
        {
            let hours = h as i64;
            out.push(diag("stuck_in_blocked","warning",format!("Task has been blocked for {hours}h"),format!("This task transitioned to blocked {hours}h ago and has had no comments or unblock attempts since. Blocked tasks are waiting for human input — check the block reason and either unblock with feedback or answer with a comment."),
                vec![action("comment","Add a comment / unblock the task",json!({}),true)],(t,t,1),
                json!({"blocked_at":t,"age_hours":format!("{h:.1}").parse::<f64>().unwrap_or(h)})));
        }
    }
    let window = float(&cfg["block_cycle_window_seconds"], 86400.);
    let mut unblocked = false;
    let mut cycles = 0;
    let mut first = 0;
    let mut last = 0;
    for ev in events {
        let t = ts(ev);
        if (t as f64) < now as f64 - window {
            continue;
        }
        match s(&ev["kind"]) {
            "blocked" => {
                if first == 0 {
                    first = t;
                }
                if unblocked {
                    cycles += 1;
                    last = t;
                    unblocked = false;
                }
            }
            "unblocked" => unblocked = true,
            _ => {}
        }
    }
    if cycles >= pos(&cfg["block_cycle_threshold"], 3) {
        let mut actions = Vec::new();
        if !id.is_empty() {
            let cmd = format!("amateras kanban events {id}");
            actions.push(cli(&format!("Check block reasons: {cmd}"), &cmd, true));
        }
        out.push(diag("block_unblock_cycling","warning",format!("Task block→unblock cycled {cycles}x in {}h",(window/3600.) as i64),
            format!("This task has been blocked {cycles} times after being unblocked, suggesting the unblock is not addressing the root cause and the worker keeps hitting the same wall. Review the block reasons in the event history; a different intervention (reassign, change scope, archive) may be needed."),actions,(or(first,now),or(last,now),cycles),json!({"cycles":cycles,"window_seconds":window as i64})));
    }
    let assignee = s(&task["assignee"]);
    if task["status"] != "ready" || truth(&task["claim_lock"]) || assignee.trim().is_empty() {
        return;
    }
    let t = or(
        latest(events, &["created", "promoted", "reclaimed", "unblocked"]),
        ts(task),
    );
    let secs = now.saturating_sub(t);
    let threshold = float(&cfg["stranded_threshold_seconds"], 1800.);
    if t == 0 || (secs as f64) < threshold {
        return;
    }
    let age_str = age(secs);
    let actions = vec![
        action(
            "reassign",
            "Reassign to a different worker",
            json!({"current_assignee":assignee}),
            false,
        ),
        cli(
            "Check dispatcher status",
            "amateras kanban diagnostics",
            false,
        ),
    ];
    out.push(diag("stranded_in_ready",level(secs,threshold),format!("Ready for {age_str} with no worker"),format!("This task has been ready for {age_str} but nothing has claimed it. Common causes: assignee '{assignee}' is misspelled, the profile was deleted, or the external worker pool for this lane is down. Confirm the assignee is correct and that a worker is actually polling for it."),
        actions,(t,t,1),json!({"ready_since":t,"age_seconds":secs,"assignee":assignee,"threshold_seconds":threshold as i64})));
}
pub fn compute_task_diagnostics(
    task: &Value,
    events: &[Value],
    runs: &[Value],
    now: Option<i64>,
    config: Option<&Value>,
    graph: Option<&Value>,
) -> Vec<Diagnostic> {
    compute_with_host(task, events, runs, now, config, graph, None)
}
pub fn compute_with_host(
    task: &Value,
    events: &[Value],
    runs: &[Value],
    now: Option<i64>,
    config: Option<&Value>,
    graph: Option<&Value>,
    host: Option<&dyn RecoveryHost>,
) -> Vec<Diagnostic> {
    let now = now.unwrap_or_else(|| crate::cron::jobs_time::now_epoch() as i64);
    let mut cfg = config
        .filter(|x| x.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !threshold(&cfg) {
        cfg["failure_threshold"] = json!(pos(&cfg["failure_limit"], 2));
    } else if cfg.get("failure_threshold").is_none() {
        cfg["failure_threshold"] = json!(2);
    }
    let mut out = Vec::new();
    let status = s(&task["status"]);
    let running = status == "running";
    out.extend(phantom(events, running, true));
    if status == "triage" {
        out.extend(triage(s(&task["id"]), now, &cfg));
    }
    out.extend(phantom(events, running, false));
    if !matches!(status, "done" | "archived" | "running") {
        failures(task, events, runs, now, &cfg, &mut out);
    }
    out.extend(graph_rule(
        task,
        events,
        now,
        graph.unwrap_or(&cfg["_graph"]),
    ));
    timed(task, events, now, &cfg, &mut out);
    if running {
        if let Some(h) = host {
            out.extend(stale(task, events, now, &cfg, h));
        }
    }
    out.sort_by_key(|d| std::cmp::Reverse((rank(d.severity), d.last_seen_at)));
    out
}
crate::hermes_cli::config::readers! {
    RawConfig {
        model,
        kanban,
    }
    ModelCfg {
        provider,
        default,
        model,
        name,
    }
    Config {
        triage_aux_status,
        auxiliary,
        kanban,
        failure_limit,
    }
    Cfg {
        spawn_failure_threshold => 3,
        failure_limit,
        crash_threshold => 2,
        blocked_stale_hours => 24,
        block_cycle_threshold,
    }
    KanbanCfg {
        diagnostics,
    }
}

crate::native::inputs::fields! {
    Payload {
        pid,
        started_at,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        auto_decompose,
        decomposer_explicit,
        main_model_visible,
        specifier_explicit,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    KanbanCfg {
        diagnostics || {},
    }
    ModelCfg {
        name || "",
        provider || "",
    }
    Slot {
        provider || "",
    }
}

crate::native::inputs::required! {
    Cfg {
        block_cycle_window_seconds,
    }
    DiagCfg {
        failure_limit,
    }
    Parent {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        failure_threshold ["failure_threshold"],
        spawn_failure_threshold ["spawn_failure_threshold"],
    }
    Config {
        failure_limit ["failure_limit"],
        model ["model"],
    }
    KanbanCfg {
        auto_decompose ["auto_decompose"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model_or_name ["default", "model", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        block_cycle_threshold,
        blocked_stale_hours => 24,
        crash_threshold => 2,
        failure_limit,
        graph ["_graph"],
        spawn_failure_threshold => 3,
    }
    Child {
        id,
        status,
    }
    Config {
        auxiliary,
        failure_limit,
        kanban,
        triage_aux_status,
    }
    Graph {
        children || [],
        parents || [],
    }
    ModelCfg {
        default_field ["default"],
        model,
    }
    Parent {
        id,
        status,
    }
    RawConfig {
        kanban,
        model,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_failure_threshold ["failure_threshold"],
        set_graph ["_graph"],
        set_kanban ["kanban"],
    }
    DiagCfg {
        set_failure_threshold ["failure_threshold"],
    }
}

crate::native::inputs::checks! {
    Child {
        status_is_todo ["status"] eq => "todo",
    }
    Status {
        has_auto_decompose ["auto_decompose"] truthy,
        has_decomposer_explicit ["decomposer_explicit"] truthy,
        has_main_model_visible ["main_model_visible"] truthy,
        has_specifier_explicit ["specifier_explicit"] truthy,
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        provider_strip ["provider"] trim true true => "",
    }
    Slot {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_and_sort() {
        let task = json!({"id":"a","status":"ready","created_at":1,"assignee":"x","consecutive_failures":2});
        let v = compute_task_diagnostics(&task, &[], &[], Some(10801), None, None);
        assert_eq!(v[0].kind, "stranded_in_ready");
        assert_eq!(v[0].severity, "critical");
        assert_eq!(v[1].kind, "repeated_failures");
        let c = config_from_kanban_config(&json!({"failure_limit":3}));
        assert!(compute_task_diagnostics(&task, &[], &[], Some(1800), Some(&c), None).is_empty());
        assert!(!severity_at_or_above(Some("unknown"), Some("error")));
    }
    #[test]
    fn events_and_parent_gate() {
        let events = [
            json!({"kind":"completion_blocked_hallucination"}),
            json!({"kind":"edited"}),
            json!({"kind":"blocked","created_at":1,"payload":{"reason":"Review-required: gate"}}),
        ];
        let graph = json!({"children":[{"id":"b","status":"todo"}]});
        let v = compute_task_diagnostics(
            &json!({"status":"blocked","id":"a"}),
            &events,
            &[],
            Some(86401),
            None,
            Some(&graph),
        );
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].kind, "review_dependency_deadlock");
        assert_eq!(v[1].kind, "stuck_in_blocked");
    }
}
