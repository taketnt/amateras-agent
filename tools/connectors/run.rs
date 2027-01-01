//! Card lifecycle. Observation is explicitly supplied by the host, with no implicit connection.
use super::{
    contract::{Actor, SettleReason, TargetState},
    live::{Handle, LiveOperations},
    operation::ConnectionOperation,
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, time::Duration};
pub const WATCH_INTERVAL_SECONDS: f64 = 5.;
pub const WAKE_SLICE_SECONDS: f64 = 0.25;
pub fn reissue(
    op: &mut ConnectionOperation,
    names: &[String],
    now: f64,
) -> Result<(), &'static str> {
    if names.is_empty() {
        return Err("unknown_target");
    }
    if !now.is_finite() || op.settled() || op.remaining_seconds(now) <= 0. {
        return Err("settled");
    }
    let mut kinds = BTreeSet::new();
    let mut unique = BTreeSet::new();
    for name in names {
        if !unique.insert(name) {
            return Err("duplicate_target");
        }
        let t = op.target(name).ok_or("unknown_target")?;
        kinds.insert(t.kind.clone());
        if !matches!(t.state(), TargetState::Failed | TargetState::Expired) {
            return Err("link_still_valid");
        }
        if t.state() == TargetState::Expired && t.kind != "connector" {
            return Err("not_allowed");
        }
    }
    if kinds.len() != 1 {
        return Err("mixed_kinds");
    }
    for name in names {
        op.transition(name, TargetState::Initiated, Actor::User, None)?;
    }
    Ok(())
}
/// Only a verified card response can skip/continue. Successful operations require backend evidence.
pub fn respond(
    live: &LiveOperations,
    profile: &str,
    session: &str,
    id: &str,
    raw: &str,
    now: f64,
    verify: impl FnOnce(&ConnectionOperation, &Value) -> bool,
) -> Result<bool, &'static str> {
    let h = live.get(profile, session, id).ok_or("unknown operation")?;
    let answer: Value = serde_json::from_str(raw).map_err(|_| "invalid answer")?;
    let mut op = h.lock().map_err(|_| "operation unavailable")?;
    if !now.is_finite()
        || op.settled()
        || op.remaining_seconds(now) <= 0.
        || !answer.is_object()
        || !verify(&op, &answer)
    {
        return Err("answer refused");
    }
    let rows = match &answer["targets"] {
        Value::Null => &[][..],
        Value::Array(a) => a.as_slice(),
        _ => return Err("invalid targets"),
    };
    let mut names = BTreeSet::new();
    for row in rows {
        let name = row["name"].as_str().ok_or("invalid target")?;
        if row["status"] != "skipped" || op.target(name).is_none() {
            return Err("backend approval required");
        }
        names.insert(name);
    }
    for name in names {
        if op.target(name).is_some_and(|t| !t.resolved()) {
            op.transition(name, TargetState::Skipped, Actor::User, None)?;
        }
    }
    if answer["settled_by"] == "continue" && !op.all_resolved() {
        op.settle(SettleReason::Continue, now);
    }
    op.settle_if_all_resolved(now);
    let done = op.settled();
    drop(op);
    if done {
        live.close(&h);
    }
    Ok(done)
}
pub trait Host {
    fn now(&self) -> f64;
    fn interrupted(&self) -> bool;
    fn prepare(&mut self, handle: &Handle) -> Result<(), &'static str>;
    fn show(&mut self, request: Value) -> Result<(), &'static str>;
    fn observe(&mut self, handle: &Handle) -> Result<(), &'static str>;
    fn wait_for_wake(&mut self, max: Duration) -> bool;
}
pub fn run_operation(
    live: &LiveOperations,
    operation: ConnectionOperation,
    host: &mut impl Host,
    note: &str,
) -> Result<Value, &'static str> {
    struct Cleanup<'a>(&'a LiveOperations, Handle);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            self.0.close(&self.1);
        }
    }
    let guard = Cleanup(live, live.open(operation)?);
    let h = &guard.1;
    let lock = || h.lock().map_err(|_| "operation unavailable");
    if host.interrupted() || !host.now().is_finite() || lock()?.remaining_seconds(host.now()) <= 0.
    {
        return Err("interrupted or expired");
    }
    host.prepare(h)?;
    let payload = {
        let mut op = lock()?;
        op.settle_if_all_resolved(host.now());
        (!op.settled()).then(|| op.request_payload())
    };
    if let Some(payload) = payload {
        host.show(payload)?
    }
    let mut due = host.now();
    loop {
        let now = host.now();
        if !now.is_finite() {
            return Err("invalid clock");
        }
        let remaining = {
            let mut op = lock()?;
            if !op.settled() {
                if host.interrupted() {
                    op.settle(SettleReason::Interrupt, now);
                } else if op.remaining_seconds(now) <= 0. {
                    op.settle(SettleReason::Deadline, now);
                } else {
                    op.settle_if_all_resolved(now);
                }
            }
            if op.settled() {
                let mut result = op.result(|_, _| String::new());
                if !result.is_object() {
                    return Err("invalid operation result");
                }
                result["status"] = json!("settled");
                result["note"] = json!(note);
                return Ok(result);
            }
            op.remaining_seconds(now)
        };
        if now >= due {
            host.observe(h)?;
            due = host.now() + WATCH_INTERVAL_SECONDS;
        } else if host.wait_for_wake(Duration::from_secs_f64(
            remaining.min(due - now).min(WAKE_SLICE_SECONDS),
        )) {
            due = now
        }
    }
}

crate::native::inputs::assign! {
    Payload {
        set_note ["note"],
        set_status ["status"] => "settled",
    }
}
