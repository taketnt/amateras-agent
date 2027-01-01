//! Public, read-only projection of persisted automation. Never probe a process,
//! run a gate or clear a wait while drawing a session card.
use super::contracts::registry::v1;
use crate::{
    gateway::{
        session_contract::AuthorityRefusal,
        session_controls::{invalid, ControlResult},
    },
    session_rules::automation::{GoalState, HeartbeatState, LoopState},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn corrupt() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}

fn visible(row: &Value) -> bool {
    !row.is_null() && row["status"] != "cleared"
}

fn select(row: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .map(|&key| (key.to_owned(), row[key].clone()))
            .collect(),
    )
}
fn optional_text(out: &mut Value, row: &Value, keys: &[&str]) -> ControlResult<()> {
    for &k in keys {
        match &row[k] {
            Value::Null => {}
            Value::String(s) if s.is_empty() => {}
            Value::String(_) => out[k] = row[k].clone(),
            _ => return Err(corrupt()),
        }
    }
    Ok(())
}
fn barrier(row: &Value, now: f64) -> Option<Value> {
    let reason = row["waiting_reason"].as_str().unwrap_or_default();
    if row["waiting_until"]
        .as_f64()
        .is_some_and(|t| t != 0. && t > now)
    {
        return Some(json!({"type":"until","until_at":row["waiting_until"],"reason":reason}));
    }
    for (kind, key) in [("session", "waiting_on_session"), ("pid", "waiting_on_pid")] {
        if !row[key].is_null() {
            return Some(json!({"type":kind,"target":row[key],"reason":reason}));
        }
    }
    None
}
fn goal_view(row: &Value, raw: &str, now: f64) -> ControlResult {
    if !visible(row) {
        return Ok(Value::Null);
    }
    let mut out = select(
        row,
        &["status", "turns_used", "max_turns", "contract", "subgoals"],
    );
    out["title"] = row["goal"].clone();
    let original: Value = serde_json::from_str(raw).map_err(|_| corrupt())?;
    if original["evidence"]
        .as_object()
        .is_some_and(|m| !m.is_empty())
    {
        for item in out["subgoals"].as_array_mut().ok_or_else(corrupt)? {
            let s = item.as_str().ok_or_else(corrupt)?;
            let mark = if original["evidence"][s][0] == "done" {
                "✓"
            } else {
                "○"
            };
            *item = format!("{mark} {s}").into()
        }
    }
    out["gates"] = Value::Array(
        row["gates"]
            .as_array()
            .ok_or_else(corrupt)?
            .iter()
            .map(|g| {
                select(
                    g,
                    &[
                        "command",
                        "timeout_seconds",
                        "max_retries",
                        "attempts",
                        "last_exit_code",
                    ],
                )
            })
            .collect(),
    );
    for (src, dst) in [("created_at", "created_at"), ("last_turn_at", "updated_at")] {
        if row[src].as_f64().is_some_and(|n| n != 0.) {
            out[dst] = row[src].clone()
        }
    }
    optional_text(
        &mut out,
        row,
        &["paused_reason", "last_verdict", "last_reason"],
    )?;
    if matches!(
        out["last_verdict"].as_str(),
        Some("needs_user" | "needs_external")
    ) {
        out["last_verdict"] = "blocked".into()
    }
    if let Some(wait) = barrier(row, now) {
        out["wait_barrier"] = wait
    }
    Ok(out)
}
fn loop_view(row: &Value, goal: &Value) -> ControlResult {
    if !visible(row) {
        return Ok(Value::Null);
    }
    let mut out = select(
        row,
        &[
            "prompt",
            "status",
            "mode",
            "interval_seconds",
            "current_delay",
            "times",
            "until",
            "max_ticks",
            "ticks_fired",
            "created_at",
            "last_fired_at",
            "next_due_at",
            "awaiting_response",
        ],
    );
    out["deferred_by_goal"] = json!(
        row["status"] == "active"
            && goal["status"] == "active"
            && goal.get("wait_barrier").is_none()
    );
    optional_text(&mut out, row, &["paused_reason", "last_stop_reason"])?;
    Ok(out)
}

// Sort recursively even when a dependency enables serde_json's preserve_order.
// The v1 digest uses signed, at least two-digit exponents for floats.
fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i != 0 {
                    out.push(',')
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                canonical(&map[key], out)
            }
            out.push('}')
        }
        Value::Array(values) => {
            out.push('[');
            for (i, v) in values.iter().enumerate() {
                if i != 0 {
                    out.push(',')
                }
                canonical(v, out)
            }
            out.push(']')
        }
        Value::Number(n) if n.is_f64() => {
            let value = n.as_f64().expect("finite JSON number");
            let repr = format!("{value:?}");
            if let Some((m, e)) = repr.split_once('e') {
                if let Ok(exp) = e.parse::<i32>() {
                    out.push_str(&format!("{m}e{exp:+03}"));
                    return;
                }
            }
            out.push_str(&repr)
        }
        _ => out.push_str(&v.to_string()),
    }
}
/// Arguments are raw goal, loop and heartbeat rows from one committed view.
pub fn snapshot(
    goal: Option<&str>,
    repeat: Option<&str>,
    beat: Option<&str>,
    now: f64,
) -> ControlResult {
    if !now.is_finite() {
        return Err(invalid());
    }
    let g = goal
        .filter(|s| !s.is_empty())
        .map(GoalState::from_json)
        .transpose()
        .map_err(|_| corrupt())?;
    let l = repeat
        .filter(|s| !s.is_empty())
        .map(LoopState::from_json)
        .transpose()
        .map_err(|_| corrupt())?;
    let h = beat
        .filter(|s| !s.is_empty())
        .map(HeartbeatState::from_json)
        .transpose()
        .map_err(|_| corrupt())?;
    let g = g.as_ref().map_or(&Value::Null, GoalState::as_value);
    let l = l.as_ref().map_or(&Value::Null, LoopState::as_value);
    let h = h.as_ref().map_or(&Value::Null, HeartbeatState::as_value);
    let updated = [
        &g["created_at"],
        &g["last_turn_at"],
        &l["created_at"],
        &l["last_fired_at"],
        &h["created_at"],
        &h["last_fired_at"],
    ]
    .into_iter()
    .filter_map(Value::as_f64)
    .filter(|n| *n != 0.)
    .reduce(f64::max);
    let goal = goal_view(g, goal.unwrap_or_default(), now)?;
    let repeat = loop_view(l, &goal)?;
    let beat = if visible(h) {
        select(
            h,
            &[
                "prompt",
                "status",
                "interval_seconds",
                "created_at",
                "last_fired_at",
                "fire_count",
            ],
        )
    } else {
        Value::Null
    };
    let mut view = json!({"goal":goal,"loop":repeat,"heartbeat":beat});
    let revision = if goal.is_null() && repeat.is_null() && beat.is_null() {
        String::new()
    } else {
        let mut bytes = String::new();
        canonical(&view, &mut bytes);
        format!("{:x}", Sha256::digest(bytes.as_bytes()))
    };
    view["revision"] = revision.into();
    view["updated_at"] = updated.map_or(json!(0), Value::from);
    v1("session.control.read")
        .ok_or_else(corrupt)?
        .check_output(&json!({"control":view}))
        .map_err(|_| corrupt())?;
    Ok(view)
}

use super::{
    method_ctx::{Clarifications, Handler, Outgoing},
    server_requests::Answer,
};
use crate::gateway::{
    session_control_actions::{self as actions, ControlPublisher, Effect},
    session_controls::{denied, fields, text, AuthorityConnection},
};
use rusqlite::Connection;

/// All viewers of a live session share the same publication order. The caller
/// owns the profile database and the mapping from public id to physical root.
pub struct Controls {
    profile: String,
    session: String,
    physical: String,
    publisher: ControlPublisher,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refresh {
    Command,
    PostTurn,
    Tool,
}
impl Controls {
    pub fn new(profile: &str, session: &str, physical: &str) -> ControlResult<Self> {
        if [profile, session, physical]
            .iter()
            .any(|v| v.trim().is_empty())
        {
            return Err(invalid());
        }
        Ok(Self {
            profile: profile.into(),
            session: session.into(),
            physical: physical.into(),
            publisher: ControlPublisher::default(),
        })
    }
    fn update(&mut self, view: Value, cause: Refresh) -> Option<Value> {
        let ticket = self.publisher.schedule();
        self.publisher.publish(
            &self.session,
            ticket,
            view,
            cause == Refresh::PostTurn,
            cause == Refresh::Tool,
        )
    }
    /// Call under the session owner's lock after a slash command, judge or tool.
    /// Send to the session stream before releasing the lock.
    pub fn refresh(
        &mut self,
        db: &Connection,
        now: f64,
        cause: Refresh,
        emit: impl FnOnce(Value),
    ) -> ControlResult<bool> {
        let view = actions::read_snapshot(db, &self.physical, now)?;
        if let Some(event) = self.update(view, cause) {
            emit(event);
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

pub trait AutomationHost: Handler {
    /// Check the live local source, admission gate and busy policy. The physical
    /// binding must still belong to this session, even for a read.
    fn check_binding(
        &self,
        actor: &AuthorityConnection,
        session: &str,
        physical: &str,
        action: Option<&str>,
    ) -> ControlResult<()>;
    /// Render only. The client decides whether to submit the continuation.
    fn continuation(&self, state: &Value) -> ControlResult<Option<String>>;
    fn scheduler(&mut self, session: &str, target: &str, effect: Effect);
    /// Assign the sequence in the owner's stream, shared with other event kinds.
    fn emit_control(&mut self, event: Value);
}
pub struct WithAutomation<'a, H> {
    pub host: &'a mut H,
    pub db: &'a mut Connection,
    pub controls: &'a mut Controls,
    pub now: f64,
}
fn handles(method: &str) -> bool {
    matches!(method, "session.control" | "session.control.read")
}
impl<H: AutomationHost> Handler for WithAutomation<'_, H> {
    fn owns(&self, a: &AuthorityConnection, s: &str) -> bool {
        self.host.owns(a, s)
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        self.host.owner(a, s)
    }
    fn accepts(&self, a: &AuthorityConnection, m: &str) -> bool {
        if handles(m) {
            self.controls.profile == a.profile()
        } else {
            self.host.accepts(a, m)
        }
    }
    fn clarifications(&self, a: &AuthorityConnection) -> Option<Clarifications<'_>> {
        self.host.clarifications(a)
    }
    fn next_outgoing(&mut self, a: &AuthorityConnection) -> Option<Outgoing> {
        self.host.next_outgoing(a)
    }
    fn profile_preference(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        self.host.profile_preference(a, m, p)
    }
    fn activity(&mut self, a: &AuthorityConnection, p: &Value) -> ControlResult<()> {
        self.host.activity(a, p)
    }
    fn answer(&mut self, a: &AuthorityConnection, answer: Answer) {
        self.host.answer(a, answer)
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        if !handles(m) {
            return self.host.call(a, m, p);
        }
        let sid = a.session(p, "session:read")?;
        let controls = &mut self.controls;
        if a.profile() != controls.profile || sid != controls.session {
            return Err(denied());
        }
        self.host.owner(a, sid)?;
        if m == "session.control.read" {
            fields(p, &["session_id", "profile"])?;
            self.host.check_binding(a, sid, &controls.physical, None)?;
            return Ok(
                json!({"control":actions::read_snapshot(self.db,&controls.physical,self.now)?}),
            );
        }
        a.session(p, "session:control")?;
        fields(p, &["session_id", "profile", "action", "args"])?;
        let action = text(&p["action"])?.trim();
        let empty = json!({});
        let args = if p["args"].is_null() {
            &empty
        } else {
            &p["args"]
        };
        actions::validate(action, args)?;
        self.host
            .check_binding(a, sid, &controls.physical, Some(action))?;
        let change = actions::apply_action(
            self.db,
            &controls.physical,
            action,
            args,
            self.now,
            |state| {
                let prompt = self.host.continuation(state)?;
                if prompt.as_ref().is_some_and(|s| !s.is_empty()) {
                    a.session(p, "session:submit")?;
                }
                Ok(prompt)
            },
        )?;
        if let Some(effect) = change.effect {
            self.host.scheduler(sid, &change.target, effect)
        }
        if let Some(event) = controls.update(change.result["control"].clone(), Refresh::Command) {
            self.host.emit_control(event)
        }
        Ok(change.result)
    }
}
