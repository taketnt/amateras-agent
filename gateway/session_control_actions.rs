//! Local goal, loop and heartbeat actions. The host owns execution managers.
use super::session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult};
use crate::{
    persistence::core::errors::AuthorityRefusal,
    session_rules::automation::{goal_round_key, GoalState},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
const ACTIONS: &[&str] = &[
    "goal.pause",
    "goal.resume",
    "goal.clear",
    "goal.unwait",
    "goal.edit",
    "subgoal.add",
    "subgoal.remove",
    "subgoal.clear",
    "loop.pause",
    "loop.resume",
    "loop.stop",
    "heartbeat.pause",
    "heartbeat.resume",
    "heartbeat.clear",
];
pub fn validate(action: &str, args: &Value) -> ControlResult<()> {
    if !ACTIONS.contains(&action) {
        return Err(invalid());
    }
    if args
        .get("expected_created_at")
        .is_some_and(|v| !v.is_number())
        || args.get("expected_title").is_some_and(|v| !v.is_string())
    {
        return Err(invalid());
    }
    match action {
        "goal.edit" | "subgoal.add" => {
            fields(args, &["text", "expected_title", "expected_created_at"])?;
            text(&args["text"])?;
            if action == "goal.edit" && !args["expected_title"].is_string() {
                return Err(invalid());
            }
        }
        "subgoal.remove" => {
            fields(args, &["index"])?;
            if args["index"].as_u64().is_none_or(|i| i == 0) {
                return Err(invalid());
            }
        }
        _ => fields(args, &[])?,
    }
    Ok(())
}
pub fn control(
    c: &AuthorityConnection,
    p: &Value,
    local_source: bool,
    execute: impl FnOnce(&str, &str, &str, &Value) -> ControlResult,
    snapshot: impl FnOnce(&str) -> ControlResult,
) -> ControlResult {
    fields(p, &["session_id", "profile", "action", "args"])?;
    let sid = c.session(p, "session:control")?;
    if !local_source {
        return Err(denied());
    }
    let action = text(&p["action"])?.trim();
    let empty = json!({});
    let args = if p["args"].is_null() {
        &empty
    } else {
        &p["args"]
    };
    validate(action, args)?;
    let (name, verb) = action.split_once('.').ok_or_else(invalid)?;
    let verb = if action == "heartbeat.clear" {
        "stop"
    } else {
        verb
    };
    let output = execute(sid, name, verb, args)?;
    let mut result = snapshot(sid)?;
    if !result.is_object() {
        return Err(invalid());
    }
    let mut dispatch = json!({});
    for field in ["type", "output", "notice", "message", "display"] {
        dispatch[field] = output[field].clone()
    }
    result["dispatch"] = dispatch;
    if !output["goal_resume"].is_null() {
        result["goal_resume"] = output["goal_resume"].clone()
    }
    Ok(result)
}
fn unavailable() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn read_metadata(db: &Connection, key: &str) -> ControlResult<Option<String>> {
    db.query_row("SELECT value FROM state_meta WHERE key=?", [key], |row| {
        row.get(0)
    })
    .optional()
    .map_err(|_| unavailable())
}
pub fn has_running_goal(db: &Connection, tip: &str) -> bool {
    read_metadata(db, &format!("goal:{tip}"))
        .ok()
        .flatten()
        .and_then(|s| GoalState::from_json(&s).ok())
        .is_some_and(|state| state.as_value()["status"] == "active")
}
/// The returned round key selects the exact outstanding wakes to withdraw.
pub fn pause_interrupted_goal(
    db: &Connection,
    tip: impl Fn() -> ControlResult<String>,
    interrupted_at: f64,
) -> ControlResult<Option<String>> {
    if !interrupted_at.is_finite() {
        return Err(invalid());
    }
    for _ in 0..3 {
        let key = format!("goal:{}", tip()?);
        let Some(raw) = read_metadata(db, &key)? else {
            return Ok(None);
        };
        let state = GoalState::from_json(&raw).map_err(|_| unavailable())?;
        let v = state.as_value();
        if v["status"] != "active"
            || ["created_at", "resumed_at"]
                .iter()
                .any(|&k| v[k].as_f64().is_some_and(|t| t > interrupted_at))
        {
            return Ok(None);
        }
        let mut next: Value = serde_json::from_str(&raw).map_err(|_| unavailable())?;
        next["status"] = json!("paused");
        next["paused_reason"] = json!("Interrupted by user. Use /goal resume to continue.");
        for k in [
            "waiting_on_pid",
            "waiting_on_session",
            "waiting_on_delegations",
            "waiting_until",
            "waiting_since",
            "waiting_reason",
        ] {
            next[k] = Value::Null;
        }
        if db
            .execute(
                "UPDATE state_meta SET value=? WHERE key=? AND value=?",
                params![next.to_string(), key, raw],
            )
            .map_err(|_| unavailable())?
            == 1
        {
            return Ok(Some(goal_round_key(&state)));
        }
    }
    Err(unavailable())
}
pub struct ControlPublisher {
    scheduled: u64,
    published: u64,
    revision: Value,
}
impl Default for ControlPublisher {
    fn default() -> Self {
        Self {
            scheduled: 0,
            published: 0,
            revision: Value::String(String::new()),
        }
    }
}
impl ControlPublisher {
    pub fn schedule(&mut self) -> u64 {
        self.scheduled = self.scheduled.saturating_add(1);
        self.scheduled
    }
    pub fn publish(
        &mut self,
        sid: &str,
        ticket: u64,
        snapshot: Value,
        only_present: bool,
        only_changed: bool,
    ) -> Option<Value> {
        let rev = snapshot.get("revision")?;
        if ticket <= self.published
            || ticket > self.scheduled
            || (only_present
                && (rev.is_null() || rev.as_str() == Some("") || rev.as_i64() == Some(0)))
            || (only_changed && rev == &self.revision)
        {
            return None;
        }
        self.published = ticket;
        self.revision = rev.clone();
        Some(
            json!({"session_id":sid,"type":"session.control.update","payload":{"control":snapshot}}),
        )
    }
}

pub fn lookup_heartbeat_actions(key: &str) -> Option<&'static str> {
    match key {
        "heartbeat.pause" => Some("pause"),
        "heartbeat.resume" => Some("resume"),
        "heartbeat.clear" => Some("stop"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Args {
        index,
        text,
    }
    Params {
        action,
        args,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        goal_resume,
    }
}

crate::native::inputs::required! {
    Args {
        expected_title,
        index_field ["index"],
        text,
    }
    Params {
        args,
    }
    Result {
        goal_resume,
    }
    Snapshot {
        revision,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Args {
        index_field ["index"],
    }
}

use crate::{
    hermes_cli::{
        goal_command::resume_token,
        goals::{manager::GoalManager, rotation::Rows},
        heartbeat::format_interval,
    },
    persistence::{
        conversation::lineage::LineageRepository,
        core::{identity::SessionId, io_guard::check_storage_io},
        sqlite::conversation::lineage::SQLiteLineageRepository,
    },
    session_rules::automation::{HeartbeatState, LoopState},
    tui_gateway::{contracts::registry::v1, methods_session_control::snapshot},
};
use rusqlite::TransactionBehavior;

/// The owner applies these changes to its live scheduler only after commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    ClearGoalContinuations,
    LoopPaused,
    LoopResumed,
    LoopStopped,
    HeartbeatPaused,
    HeartbeatResumed,
    HeartbeatStopped,
}
pub struct Change {
    pub result: Value,
    pub target: String,
    pub effect: Option<Effect>,
}

// Resolve the physical segment once, inside the same transaction as the three
// reads and any update. Do not follow a second lineage from a caller-owned key.
struct LockedRows<'a>(&'a Connection);
impl Rows for LockedRows<'_> {
    fn tip(&self, _: &str) -> Option<String> {
        None
    }
    fn read(&mut self, key: &str) -> Result<Option<String>, &'static str> {
        read_metadata(self.0, key).map_err(|_| "state read failed")
    }
    fn replace(&mut self, key: &str, raw: &str, next: &str) -> Result<bool, &'static str> {
        self.0
            .execute(
                "UPDATE state_meta SET value=? WHERE key=? AND value=?",
                [next, key, raw],
            )
            .map(|n| n == 1)
            .map_err(|_| "state write failed")
    }
}
fn target(db: &Connection, physical: &str) -> ControlResult<String> {
    if physical.trim().is_empty() {
        return Err(invalid());
    }
    SQLiteLineageRepository::new(db)
        .tip(SessionId(physical.to_owned()))
        .map(|s| s.0)
        .map_err(|_| unavailable())
}
fn projection(db: &Connection, id: &str, now: f64) -> ControlResult {
    let read = |name: &str| read_metadata(db, &format!("{name}:{id}"));
    snapshot(
        read("goal")?.as_deref(),
        read("loop")?.as_deref(),
        read("heartbeat")?.as_deref(),
        now,
    )
}
pub fn read_snapshot(db: &Connection, physical: &str, now: f64) -> ControlResult {
    check_storage_io("read session controls").map_err(|_| unavailable())?;
    let tx = db.unchecked_transaction().map_err(|_| unavailable())?;
    let view = projection(&tx, &target(&tx, physical)?, now)?;
    tx.commit().map_err(|_| unavailable())?;
    Ok(view)
}

#[derive(Default)]
struct Dispatch {
    output: Option<String>,
    effect: Option<Effect>,
    prompt: Option<String>,
    token: Option<String>,
}
impl Dispatch {
    fn say(output: impl Into<String>) -> Self {
        Self {
            output: Some(output.into()),
            ..Self::default()
        }
    }
    fn with(mut self, effect: Effect) -> Self {
        self.effect = Some(effect);
        self
    }
    fn finish(self, view: Value, target: String) -> ControlResult<Change> {
        let sending = self.prompt.is_some();
        let mut result = json!({"control":view,"dispatch":{
 "type":if sending{"send"}else{"exec"},
 "output":if sending{None}else{self.output.as_ref()},
 "notice":if sending{self.output.as_ref()}else{None},
 "display":sending.then_some("/goal resume"),
 "message":self.prompt}});
        if let Some(token) = self.token {
            result["goal_resume"] = token.into()
        }
        v1("session.control")
            .ok_or_else(invalid)?
            .check_output(&result)
            .map_err(|_| unavailable())?;
        Ok(Change {
            result,
            target,
            effect: self.effect,
        })
    }
}
fn no_goal() -> AuthorityRefusal {
    AuthorityRefusal::new("goal_not_active")
}
fn mutate_goal(
    rows: &mut LockedRows<'_>,
    id: &str,
    action: &str,
    args: &Value,
    now: f64,
    continuation: impl FnOnce(&Value) -> ControlResult<Option<String>>,
) -> ControlResult<Dispatch> {
    let Some(mut manager) = GoalManager::load(rows, id).map_err(|_| unavailable())? else {
        return match action {
            "goal.pause" => Ok(Dispatch::say("No goal set.")),
            "goal.resume" => Ok(Dispatch::say("No goal to resume.")),
            "goal.unwait" => Ok(Dispatch::say("No wait barrier set.")),
            "goal.clear" => {
                Ok(Dispatch::say("No active goal.").with(Effect::ClearGoalContinuations))
            }
            _ => Err(no_goal()),
        };
    };
    let state = manager.state();
    let active = matches!(state["status"].as_str(), Some("active" | "paused"));
    if !active && (action == "goal.edit" || action.starts_with("subgoal.")) {
        return Err(no_goal());
    }
    if args
        .get("expected_title")
        .is_some_and(|title| title != &state["goal"])
        || args
            .get("expected_created_at")
            .is_some_and(|created| created.as_f64() != state["created_at"].as_f64())
    {
        return Err(invalid());
    }
    let title = text(&state["goal"])?.to_owned();
    let response = match action {
        "goal.edit" => {
            manager
                .edit(text(&args["text"])?, &title)
                .map_err(|_| invalid())?;
            Dispatch::default()
        }
        "goal.pause" => {
            manager.pause("user-paused");
            Dispatch::say(format!("⏸ Goal paused: {title}")).with(Effect::ClearGoalContinuations)
        }
        "goal.resume" => {
            manager.resume(now, None, None).map_err(|_| invalid())?;
            let state = manager.state();
            let turns = state["max_turns"]
                .as_i64()
                .ok_or_else(invalid)?
                .saturating_sub(state["turns_used"].as_i64().ok_or_else(invalid)?);
            let mut dispatch = Dispatch::say(format!(
                "▶ Goal resumed: {title}\n{turns} more turns before it pauses again."
            ));
            if let Some(prompt) = continuation(state)?.filter(|s| !s.is_empty()) {
                dispatch.token = Some(resume_token(state, &prompt));
                dispatch.prompt = Some(prompt);
            }
            dispatch
        }
        "goal.clear" => {
            manager.clear();
            Dispatch::say(if active {
                "✓ Goal cleared."
            } else {
                "No active goal."
            })
            .with(Effect::ClearGoalContinuations)
        }
        "goal.unwait" => {
            if state["waiting_on_session"].is_null()
                && state["waiting_on_pid"].is_null()
                && state["waiting_until"].as_f64() == Some(0.)
            {
                return Ok(Dispatch::say("No wait barrier set."));
            }
            manager.stop_waiting();
            Dispatch::say("▶ Wait barrier cleared — goal loop resumes.")
        }
        "subgoal.add" => {
            let added = text(&args["text"])?.trim();
            manager.add_subgoal(added).map_err(|_| invalid())?;
            let index = manager.state()["subgoals"]
                .as_array()
                .ok_or_else(invalid)?
                .len();
            Dispatch::say(format!("✓ Added subgoal {index}: {added}"))
        }
        "subgoal.remove" => {
            let index = args["index"]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or_else(invalid)?;
            let item = state["subgoals"]
                .get(index.checked_sub(1).ok_or_else(invalid)?)
                .and_then(Value::as_str)
                .ok_or_else(invalid)?
                .to_owned();
            manager.remove_subgoal(index).map_err(|_| invalid())?;
            Dispatch::say(format!("✓ Removed subgoal {index}: {item}"))
        }
        "subgoal.clear" => {
            let count = state["subgoals"].as_array().ok_or_else(invalid)?.len();
            manager.clear_subgoals();
            Dispatch::say(match count {
                0 => "No subgoals to clear.".into(),
                1 => "✓ Cleared 1 subgoal.".into(),
                _ => format!("✓ Cleared {count} subgoals."),
            })
        }
        _ => return Err(invalid()),
    };
    manager.save(rows).map_err(|_| unavailable())?;
    Ok(response)
}

fn cadence(row: &Value) -> String {
    let interval = |key: &str| row[key].as_f64().unwrap_or_default() as i64;
    if row["mode"] == "self_paced" {
        let delay = interval("current_delay");
        if delay == 0 {
            "self-paced".into()
        } else {
            format!("self-paced, currently {}", format_interval(delay))
        }
    } else {
        format!("every {}", format_interval(interval("interval_seconds")))
    }
}
fn schedule_change(
    rows: &mut LockedRows<'_>,
    id: &str,
    action: &str,
    now: f64,
) -> ControlResult<Dispatch> {
    let (kind, verb) = action.split_once('.').ok_or_else(invalid)?;
    let stop = matches!(verb, "clear" | "stop");
    // A saved heartbeat can answer /loop only if there is no eligible loop.
    // Its own controls must never modify a newer loop.
    for name in ["loop", "heartbeat"] {
        if kind == "heartbeat" && name == "loop" {
            continue;
        }
        let key = format!("{name}:{id}");
        let Some(raw) = rows
            .read(&key)
            .map_err(|_| unavailable())?
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let beat = name == "heartbeat";
        let state = if beat {
            HeartbeatState::from_json(&raw)
                .map_err(|_| unavailable())?
                .as_value()
                .clone()
        } else {
            LoopState::from_json(&raw)
                .map_err(|_| unavailable())?
                .as_value()
                .clone()
        };
        let active = matches!(state["status"].as_str(), Some("active" | "paused"));
        if state["status"] == "cleared" || (!active && (beat || verb == "pause")) {
            continue;
        }
        if !beat && stop && !active {
            if let Some(other) = rows
                .read(&format!("heartbeat:{id}"))
                .map_err(|_| unavailable())?
                .filter(|s| !s.is_empty())
            {
                let saved = HeartbeatState::from_json(&other).map_err(|_| unavailable())?;
                if matches!(
                    saved.as_value()["status"].as_str(),
                    Some("active" | "paused")
                ) {
                    continue;
                }
            }
        }
        let mut next: Value = serde_json::from_str(&raw).map_err(|_| unavailable())?;
        let prompt = state["prompt"].as_str().ok_or_else(unavailable)?;
        let response = match verb {
            "pause" => {
                next["status"] = "paused".into();
                if !beat {
                    next["paused_reason"] = "user-paused".into()
                }
                Dispatch::say(format!(
                    "⏸ Loop paused: {prompt}\nUse /loop resume to continue."
                ))
                .with(if beat {
                    Effect::HeartbeatPaused
                } else {
                    Effect::LoopPaused
                })
            }
            "resume" => {
                next["status"] = "active".into();
                if beat {
                    next["last_fired_at"] = now.into()
                } else {
                    let delay = ["current_delay", "interval_seconds"]
                        .into_iter()
                        .filter_map(|key| state[key].as_f64())
                        .find(|d| *d > 0.)
                        .unwrap_or(5.)
                        .min(5.);
                    next["next_due_at"] = (now + delay).into();
                    next["paused_reason"] = Value::Null;
                }
                Dispatch::say(format!("▶ Loop resumed ({}): {prompt}", cadence(&state))).with(
                    if beat {
                        Effect::HeartbeatResumed
                    } else {
                        Effect::LoopResumed
                    },
                )
            }
            "stop" | "clear" => {
                next["status"] = "cleared".into();
                Dispatch::say("✓ Loop stopped.").with(if beat {
                    Effect::HeartbeatStopped
                } else {
                    Effect::LoopStopped
                })
            }
            _ => return Err(invalid()),
        };
        if !beat && !stop {
            next["awaiting_response"] = false.into();
            next["queued_turn"] = "".into();
        }
        if !rows
            .replace(&key, &raw, &next.to_string())
            .map_err(|_| unavailable())?
        {
            return Err(unavailable());
        }
        return Ok(response);
    }
    Ok(Dispatch::say(match (kind, verb) {
        ("loop", "pause") => "No loop set.",
        ("loop", "resume") => "No loop to resume.",
        _ => "No active loop.",
    }))
}

/// Run inside the owner's admission and local-source checks. The continuation
/// builder only renders text. A denial or invalid final snapshot rolls back the
/// write before the scheduler or the event stream can observe it.
pub fn apply_action(
    db: &mut Connection,
    physical: &str,
    action: &str,
    args: &Value,
    now: f64,
    continuation: impl FnOnce(&Value) -> ControlResult<Option<String>>,
) -> ControlResult<Change> {
    validate(action, args)?;
    if !now.is_finite() {
        return Err(invalid());
    }
    check_storage_io("write session controls").map_err(|_| unavailable())?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| unavailable())?;
    let id = target(&tx, physical)?;
    let mut rows = LockedRows(&tx);
    let dispatch = if action.starts_with("goal.") || action.starts_with("subgoal.") {
        mutate_goal(&mut rows, &id, action, args, now, continuation)?
    } else {
        schedule_change(&mut rows, &id, action, now)?
    };
    let view = projection(&tx, &id, now)?;
    let change = dispatch.finish(view, id)?;
    tx.commit().map_err(|_| unavailable())?;
    Ok(change)
}
