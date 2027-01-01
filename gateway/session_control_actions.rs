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
fn read_goal(db: &Connection, key: &str) -> ControlResult<Option<String>> {
    db.query_row("SELECT value FROM state_meta WHERE key=?", [key], |row| {
        row.get(0)
    })
    .optional()
    .map_err(|_| unavailable())
}
pub fn has_running_goal(db: &Connection, tip: &str) -> bool {
    read_goal(db, &format!("goal:{tip}"))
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
        let Some(raw) = read_goal(db, &key)? else {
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
#[derive(Default)]
pub struct ControlPublisher {
    scheduled: u64,
    published: u64,
    revision: Value,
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
