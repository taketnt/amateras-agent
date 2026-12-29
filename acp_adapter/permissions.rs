//! Trusted local permission UI. The request channel belongs to one prompt.
use crate::approval::{context::approval_timeout, gate::Choice};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::Duration,
};

pub(super) fn next_id(prefix: &str) -> String {
    static IDS: AtomicU64 = AtomicU64::new(1);
    format!("{prefix}-{}", IDS.fetch_add(1, Ordering::Relaxed))
}
pub fn build_permission_options(permanent: bool, session: bool, reject_always: bool) -> Vec<Value> {
    let option = |id: &str, kind: &str, name: &str| json!({"optionId":id,"kind":kind,"name":name});
    let mut options = vec![option("allow_once", "allow_once", "Allow once")];
    if session {
        options.push(option("allow_session", "allow_always", "Allow for session"));
        if permanent {
            options.push(option("allow_always", "allow_always", "Allow always"));
        }
    }
    options.push(option("deny", "reject_once", "Deny"));
    if session && reject_always {
        options.push(option("deny_always", "reject_always", "Deny always"));
    }
    options
}
/// Inputs must be display-safe strings from the trusted host.
pub fn build_permission_tool_call(command: &str, description: &str) -> Value {
    let (title, text) = if description.is_empty() {
        (command.to_string(), format!("$ {command}"))
    } else {
        (
            format!("{description}: {command}"),
            format!("{description}\n$ {command}"),
        )
    };
    json!({"toolCallId":next_id("perm-check"),"title":title,"kind":"execute","status":"pending",
        "content":[{"type":"content","content":{"type":"text","text":text}}],
        "rawInput":{"command":command,"description":description}})
}
pub fn resolve_permission_timeout(explicit: Option<f64>, config: &Value) -> Duration {
    match explicit {
        Some(s) => Duration::try_from_secs_f64(s).unwrap_or_default(),
        None => Duration::from_secs(approval_timeout(config, 86400)),
    }
}

pub trait LocalPermissionUi {
    fn request(
        &mut self,
        session: &str,
        call: &Value,
        options: &[Value],
    ) -> Option<Receiver<Value>>;
    fn cancel(&mut self, id: &str);
    fn update(&mut self, status: Value);
}
fn selected(reply: &Value, options: &[Value]) -> Choice {
    let out = &reply["outcome"];
    if out["outcome"] != "selected" {
        return Choice::Deny;
    }
    let id = &out["optionId"];
    let Some(option) = options.iter().find(|o| o["optionId"] == *id) else {
        return Choice::Deny;
    };
    match (id.as_str(), option["kind"].as_str()) {
        (Some("allow_once"), Some("allow_once")) => Choice::Once,
        (Some("allow_session"), Some("allow_always")) => Choice::Session,
        (Some("allow_always"), Some("allow_always")) => Choice::Always,
        _ => Choice::Deny,
    }
}
pub fn await_permission(
    ui: &mut dyn LocalPermissionUi,
    session: &str,
    call: &Value,
    options: &[Value],
    timeout: Duration,
) -> (Choice, bool) {
    let Some(id) = call["toolCallId"].as_str().filter(|s| !s.is_empty()) else {
        return (Choice::Deny, false);
    };
    if session.trim().is_empty() || timeout.is_zero() {
        return (Choice::Deny, timeout.is_zero());
    }
    let Some(channel) = ui.request(session, call, options) else {
        return (Choice::Deny, false);
    };
    let result = match channel.recv_timeout(timeout) {
        Ok(reply) => (selected(&reply, options), false),
        Err(reason) => {
            ui.cancel(id);
            (Choice::Deny, reason == RecvTimeoutError::Timeout)
        }
    };
    let status = if result.0 == Choice::Deny {
        "failed"
    } else {
        "completed"
    };
    ui.update(json!({"toolCallId":id,"status":status}));
    result
}
