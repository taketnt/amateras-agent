//! Local goal state and guarded transitions. Evaluations are supplied by the caller.
use super::{
    progress,
    rotation::{self, Result, Rows},
};
pub use crate::session_rules::automation::DEFAULT_MAX_TURNS;
use crate::session_rules::automation::{goal_round_key, GoalState};
use serde_json::{json, Value};
pub const BLOCKER_RECHECK_DELAYS: [u64; 3] = [120, 300, 600];
#[derive(Debug, PartialEq)]
pub struct Judgment {
    pub verdict: String,
    pub reason: String,
    pub parse_failed: bool,
    pub seconds: Option<u64>,
}
impl Judgment {
    pub fn blocked(&self) -> bool {
        matches!(
            self.verdict.as_str(),
            "blocked" | "needs_user" | "needs_external"
        )
    }
}
fn object(raw: &str) -> Option<Value> {
    let mut s = raw.trim();
    if s.starts_with("\x60\x60\x60") {
        s = s.trim_matches('\x60');
        if let Some((_, body)) = s.split_once('\n') {
            s = body;
        }
    }
    let parsed = serde_json::from_str::<Value>(s).ok().or_else(|| {
        let (_, r) = s.split_once('{')?;
        let (body, _) = r.split_once('}')?;
        serde_json::from_str(&format!("{{{body}}}")).ok()
    })?;
    parsed.is_object().then_some(parsed)
}
pub fn parse_judge_response(raw: &str) -> Judgment {
    let Some(data) = object(raw) else {
        return Judgment {
            verdict: "continue".into(),
            reason: if raw.is_empty() {
                "judge returned empty response".into()
            } else {
                format!(
                    "judge reply was not JSON: {:?}",
                    progress::truncate(raw, 200)
                )
            },
            parse_failed: true,
            seconds: None,
        };
    };
    let mut reason = data["reason"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("no reason provided")
        .to_owned();
    let done = match &data["done"] {
        Value::String(s) => matches!(
            s.trim().to_lowercase().as_str(),
            "true" | "yes" | "1" | "done"
        ),
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::Object(o) => !o.is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => false,
    };
    let mut verdict = data["verdict"]
        .as_str()
        .map(|s| s.trim().to_lowercase().replace(['-', ' '], "_"))
        .unwrap_or_else(|| {
            if done {
                "done".into()
            } else {
                "continue".into()
            }
        });
    let mut seconds = None;
    match verdict.as_str() {
        "done" | "blocked" | "needs_user" | "needs_external" | "continue" => {}
        "wait" => {
            seconds = ["wait_for_seconds", "seconds", "wait_seconds"]
                .into_iter()
                .find_map(|k| {
                    data[k]
                        .as_u64()
                        .or_else(|| data[k].as_str()?.trim().parse().ok())
                        .filter(|n| *n > 0)
                });
            if seconds.is_none() {
                verdict = "continue".into();
                reason.push_str(" (wait verdict had no target — continuing)");
            }
        }
        _ => verdict = "continue".into(),
    }
    Judgment {
        verdict,
        reason,
        parse_failed: false,
        seconds,
    }
}
fn key(id: &str) -> String {
    format!("goal:{id}")
}
fn decode(raw: &str) -> Result<Value> {
    let original: Value = serde_json::from_str(raw).map_err(|_| "bad goal row")?;
    if !original["goal"].is_string() {
        return Err("missing goal");
    }
    let mut out = GoalState::from_json(raw)?.as_value().clone();
    for (k, v) in original.as_object().ok_or("goal must be an object")? {
        if out.get(k).is_none() {
            out[k] = v.clone();
        }
    }
    for (k, v) in [
        ("evidence", json!({})),
        ("criteria_initialized", json!(false)),
        ("blocker_checks", json!(0)),
        ("blocker_since", json!(0.0)),
        ("next_blocker_check_at", json!(0.0)),
        ("blocker_seq", Value::Null),
        ("blocker_verify_pending", json!(false)),
    ] {
        if out.get(k).is_none() {
            out[k] = v;
        }
    }
    if !out["evidence"].is_object()
        || !matches!(
            out["status"].as_str(),
            Some("active" | "done" | "paused" | "cleared")
        )
    {
        return Err("invalid goal state");
    }
    Ok(out)
}
fn count(d: &Value, k: &str) -> i64 {
    d[k].as_i64().unwrap_or_default()
}
fn clear_wait(d: &mut Value) {
    for k in ["waiting_on_pid", "waiting_on_session", "waiting_reason"] {
        d[k] = Value::Null
    }
    for k in ["waiting_since", "waiting_until"] {
        d[k] = json!(0.0)
    }
    d["waiting_on_delegations"] = json!(0);
}
fn pause(d: &mut Value, reason: &str) {
    clear_wait(d);
    d["status"] = json!("paused");
    d["paused_reason"] = json!(reason);
}
/// A manager holds the snapshot as well as the staged changes. A failed CAS never silently retries against a replacement.
#[derive(Clone)]
pub struct GoalManager {
    session: String,
    snapshot: Value,
    state: Value,
}
impl GoalManager {
    pub fn load(db: &mut impl Rows, id: &str) -> Result<Option<Self>> {
        let session = rotation::live_session(db, id, key)?;
        let Some(raw) = db.read(&key(&session))? else {
            return Ok(None);
        };
        let state = decode(&raw)?;
        if state["status"] == "cleared" {
            return Ok(None);
        }
        Ok(Some(Self {
            session,
            snapshot: state.clone(),
            state,
        }))
    }
    pub fn save(&mut self, db: &mut impl Rows) -> Result<()> {
        let next = decode(&self.state.to_string())?;
        let bytes = next.to_string();
        let landed = rotation::claimed_write(
            db,
            &self.session,
            key,
            rotation::matches_snapshot(|s| decode(s).ok(), &self.snapshot),
            |db, id, expected| db.replace(&key(id), expected, &bytes),
        )?;
        self.session = landed.ok_or("goal changed while saving")?;
        self.snapshot = next.clone();
        self.state = next;
        Ok(())
    }
    pub fn state(&self) -> &Value {
        &self.state
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn accepts_reply_at(&self, submitted: f64) -> bool {
        self.state["blocker_since"]
            .as_f64()
            .is_some_and(|t| t > 0. && submitted > t)
    }
    pub fn display_subgoals(&self) -> Vec<String> {
        let d = &self.state;
        let show = d["evidence"].as_object().is_some_and(|o| !o.is_empty());
        d["subgoals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|s| {
                if !show {
                    s.into()
                } else {
                    format!(
                        "{} {s}",
                        if d["evidence"][s][0] == "done" {
                            "✓"
                        } else {
                            "○"
                        }
                    )
                }
            })
            .collect()
    }
    pub fn edit(&mut self, text: &str, expected_title: &str) -> Result<()> {
        if self.state["goal"] != expected_title || text.trim().is_empty() {
            return Err("empty or superseded objective");
        }
        self.state["edited_round_key"] = json!(goal_round_key(&GoalState::from_json(
            &self.state.to_string()
        )?));
        self.state["goal"] = json!(text.trim());
        Ok(())
    }
    pub fn clear(&mut self) {
        self.state["status"] = json!("cleared");
    }
    pub fn stop_waiting(&mut self) {
        clear_wait(&mut self.state);
    }
    pub fn wait_on(
        &mut self,
        now: f64,
        pid: u32,
        reason: &str,
        alive: impl FnOnce(u32) -> bool,
    ) -> Result<()> {
        if self.state["status"] != "active" || !now.is_finite() || pid == 0 || !alive(pid) {
            return Err("requires active goal and live process");
        }
        clear_wait(&mut self.state);
        self.state["waiting_on_pid"] = json!(pid);
        self.state["waiting_since"] = json!(now);
        self.state["waiting_reason"] = if reason.trim().is_empty() {
            Value::Null
        } else {
            json!(reason.trim())
        };
        Ok(())
    }
    pub fn add_subgoal(&mut self, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err("subgoal text is empty");
        }
        self.state["subgoals"]
            .as_array_mut()
            .ok_or("missing subgoals")?
            .push(json!(text));
        Ok(())
    }
    pub fn remove_subgoal(&mut self, index: usize) -> Result<()> {
        let items = self.state["subgoals"]
            .as_array_mut()
            .ok_or("missing subgoals")?;
        if index == 0 || index > items.len() {
            return Err("index out of range");
        }
        let item = items.remove(index - 1);
        if let (Some(e), Some(text)) = (self.state["evidence"].as_object_mut(), item.as_str()) {
            e.remove(text);
        }
        self.state["criteria_initialized"] = json!(true);
        Ok(())
    }
    pub fn clear_subgoals(&mut self) {
        self.state["subgoals"] = json!([]);
        self.state["evidence"] = json!({});
        self.state["criteria_initialized"] = json!(true);
    }
    pub fn pause(&mut self, reason: &str) {
        pause(&mut self.state, reason)
    }
    pub fn resume(&mut self, now: f64, reset: Option<bool>, max: Option<i64>) -> Result<()> {
        if !now.is_finite() || max.is_some_and(|n| n <= 0) {
            return Err("invalid budget or time");
        }
        let d = &mut self.state;
        if let Some(n) = max {
            d["max_turns"] = json!(n)
        }
        clear_wait(d);
        d["status"] = json!("active");
        d["paused_reason"] = Value::Null;
        d["resumed_at"] = json!(now);
        d["blocker_checks"] = json!(0);
        d["next_blocker_check_at"] = json!(0.0);
        d["blocker_verify_pending"] = json!(false);
        if reset != Some(false) {
            d["round"] = json!(count(d, "round").saturating_add(1));
            d["edited_round_key"] = json!("");
            if reset == Some(true)
                || max.is_some()
                || count(d, "turns_used") >= count(d, "max_turns")
            {
                d["turns_used"] = json!(0)
            }
        }
        Ok(())
    }
    /// Process and session barriers are observed by the host, never inferred from judge text.
    pub fn is_waiting(
        &mut self,
        now: f64,
        live: i64,
        still_running: impl FnOnce(&Value, &Value) -> bool,
    ) -> bool {
        let d = &mut self.state;
        let until = d["waiting_until"].as_f64().unwrap_or_default();
        let since = d["waiting_since"].as_f64().unwrap_or_default();
        let jobs = count(d, "waiting_on_delegations");
        if until > now && (jobs == 0 || live >= jobs) {
            return true;
        }
        if until == 0.
            && (since == 0. || now - since <= 1800.)
            && (!d["waiting_on_pid"].is_null() || !d["waiting_on_session"].is_null())
            && still_running(&d["waiting_on_pid"], &d["waiting_on_session"])
        {
            return true;
        }
        clear_wait(d);
        false
    }
    /// Consume only an explicitly provided evaluation. This function does not initiate inference.
    pub fn evaluate_after_turn(
        &mut self,
        now: f64,
        report: &str,
        reply: Option<&str>,
        gates_passed: impl FnOnce(&[Value]) -> bool,
    ) -> Result<bool> {
        let d = &mut self.state;
        if !now.is_finite()
            || d["status"] != "active"
            || !d["waiting_on_pid"].is_null()
            || !d["waiting_on_session"].is_null()
            || d["waiting_until"].as_f64().unwrap_or_default() > 0.
        {
            return Err("inactive or waiting");
        }
        let gates = d["gates"].as_array().map(Vec::as_slice).unwrap_or_default();
        if !gates.is_empty() && !gates_passed(gates) {
            return Err("quality gate not satisfied");
        }
        let j = reply.map(parse_judge_response).unwrap_or(Judgment {
            verdict: "continue".into(),
            reason: "judge transport failure".into(),
            parse_failed: false,
            seconds: None,
        });
        if let Some(data) = reply.and_then(object) {
            progress::reconcile(d, report, &data);
        }
        d["turns_used"] = json!(count(d, "turns_used").saturating_add(1));
        d["last_turn_at"] = json!(now);
        d["last_verdict"] = json!(j.verdict);
        d["last_reason"] = json!(j.reason);
        for (k, failed) in [
            ("consecutive_parse_failures", j.parse_failed),
            ("consecutive_transport_failures", reply.is_none()),
        ] {
            d[k] = json!(if failed {
                count(d, k).saturating_add(1)
            } else {
                0
            })
        }
        match j.verdict.as_str() {
            "wait" => {
                d["waiting_since"] = json!(now);
                d["waiting_until"] = json!(now + j.seconds.unwrap_or_default() as f64);
                d["waiting_reason"] = json!(j.reason);
            }
            "done" => d["status"] = json!("done"),
            "needs_user" | "needs_external" => {
                d["blocker_since"] = json!(now);
                d["blocker_checks"] = json!(0);
                d["blocker_verify_pending"] = json!(false);
                d["next_blocker_check_at"] = json!(if j.verdict == "needs_external" {
                    now + 120.
                } else {
                    0.
                });
                pause(d, &format!("waiting on you: {}", j.reason))
            }
            "blocked" => pause(d, &format!("judged unachievable: {}", j.reason)),
            _ if count(d, "consecutive_transport_failures") >= 5 => {
                pause(d, "judge API unreachable")
            }
            _ if count(d, "consecutive_parse_failures") >= 3 => {
                pause(d, "judge model returned unparseable output")
            }
            _ if count(d, "turns_used") >= count(d, "max_turns") => {
                pause(d, "turn budget exhausted")
            }
            _ => return Ok(true),
        }
        Ok(false)
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct GoalContract {
        outcome: String => "",
        verification: String => "",
        constraints: String => "",
        boundaries: String => "",
        stop_when: String => "",
    }
}

pub fn lookup_contract_labels(key: &str) -> Option<&'static str> {
    match key {
        "outcome" => Some("Outcome"),
        "verification" => Some("Verification"),
        "constraints" => Some("Constraints"),
        "boundaries" => Some("Boundaries"),
        "stop_when" => Some("Stop when blocked"),
        _ => None,
    }
}

pub fn lookup_contract_aliases(key: &str) -> Option<&'static str> {
    match key {
        "outcome" | "goal" | "done" | "done when" => Some("outcome"),
        "verification" | "verify" | "verified by" | "evidence" | "proof" => Some("verification"),
        "constraints" | "constraint" | "preserve" | "must not" | "do not change" => {
            Some("constraints")
        }
        "boundaries" | "boundary" | "scope" | "allowed" | "files" => Some("boundaries"),
        "stop when" | "stop_when" | "blocked" | "stop if blocked" | "give up when" => {
            Some("stop_when")
        }
        _ => None,
    }
}

pub const ORDERED_CONTRACT_FIELDS: &[&str] = &[
    "outcome",
    "verification",
    "constraints",
    "boundaries",
    "stop_when",
];

crate::native::patterns::compiled!(JSON_OBJECT_PATTERN, r#"(?s)\{.*?\}"#);

crate::native::inputs::fields! {
    Msg {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        attempts || 0,
        blocker_seq,
        blocker_since || 0,
        blocker_verify_pending,
        command || "",
        contract,
        criteria_initialized,
        done,
        evidence || {},
        frozen,
        gates || [],
        goal => "",
        last_exit_code,
        last_output_tail || "",
        last_reason,
        last_verdict,
        max_retries,
        max_turns,
        paused_reason,
        reason || "",
        resumed_at || 0,
        status => "active",
        subgoals || [],
        timeout_seconds,
        verdict,
        waiting_on_pid,
        waiting_on_session,
        waiting_reason,
    }
}

pub const DEFAULT_JUDGE_TIMEOUT: f64 = 30.0;
pub const DEFAULT_JUDGE_MAX_TOKENS: usize = 4096;
pub const DEFAULT_MAX_CONSECUTIVE_PARSE_FAILURES: usize = 3;
pub const DEFAULT_MAX_CONSECUTIVE_TRANSPORT_FAILURES: usize = 5;
pub const DEFAULT_GATE_TIMEOUT_SECONDS: usize = 300;
pub const DEFAULT_GATE_MAX_RETRIES: usize = 3;
pub const MAX_BARRIER_WAIT_S: usize = 30 * 60;
pub const GATE_OUTPUT_TAIL_CHARS: usize = 3000;
pub const FREEZE_MAX_FILES: usize = 10_000;
pub const DB_BOOTSTRAP_LOOP_WAIT_S: f64 = 0.25;
pub const DB_BOOTSTRAP_INIT_WAIT_S: f64 = 1.5;
pub const GOAL_REPASTE_MIN_CHARS: usize = 400;
pub const GOAL_REPASTE_MIN_SHARE: f64 = 0.8;

crate::native::inputs::required! {
    Common {
        response,
    }
    Data {
        last_exit_code,
        waiting_on_pid,
        waiting_on_session,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        edited_round_key || "",
    }
    Decision {
        continuation_prompt || "",
        verdict,
    }
    GateDecision {
        reason => "",
        should_continue,
    }
    WaitDirective {
        seconds || 0,
    }
}

crate::native::inputs::assign! {
    Common {
        set_response ["response"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_blocker_verify_pending ["blocker_verify_pending"] truthy,
        has_criteria_initialized ["criteria_initialized"] truthy,
    }
    Decision {
        verdict_is_gate_failed ["verdict"] eq => "gate_failed",
    }
    GateDecision {
        has_should_continue ["should_continue"] truthy,
    }
    Msg {
        role_is_user ["role"] eq => "user",
    }
}

crate::native::inputs::normalized! {
    Data {
        reason_strip ["reason"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn judge_has_only_timed_waits() {
        let j = parse_judge_response(r#"{"verdict":"wait","pid":4}"#);
        assert_eq!(j.verdict, "continue");
        let j = parse_judge_response("reply {\"verdict\":\"wait\",\"seconds\":\"4\"}");
        assert_eq!(j.seconds, Some(4));
        assert!(parse_judge_response("error").parse_failed);
    }
    #[test]
    fn pause_and_resume_preserve_evidence() {
        let state = decode(r#"{"goal":"a and b","max_turns":3}"#).unwrap();
        let mut m = GoalManager {
            session: "s".into(),
            snapshot: state.clone(),
            state,
        };
        assert!(!m
            .evaluate_after_turn(
                1.,
                "ok",
                Some(r#"{"criteria":["a","b"],"updates":[[1,"done",1]],"verdict":"needs user"}"#),
                |_| true
            )
            .unwrap());
        assert_eq!(m.display_subgoals(), ["✓ a", "○ b"]);
        assert!(!m.accepts_reply_at(1.));
        assert!(m.accepts_reply_at(2.));
        m.resume(3., None, None).unwrap();
        assert_eq!(m.state()["round"], 1);
        for i in 0..2 {
            m.evaluate_after_turn(4. + i as f64, "", Some("bad"), |_| true)
                .unwrap();
        }
        assert_eq!(m.state()["status"], "paused");
    }
}
