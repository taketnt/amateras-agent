//! Process identifiers are routing hints. Authorization requires a trusted caller identity.
use crate::terminal_backends::process_registry::{Checkpoint, ProcessHost};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Caller {
    pub task_id: String,
    pub session_key: String,
    pub sandbox_key: String,
}
impl Caller {
    pub fn identified(&self) -> bool {
        !self.task_id.trim().is_empty() || !self.session_key.trim().is_empty()
    }
}
pub fn caller_session_key(caller: &Caller) -> &str {
    &caller.session_key
}
fn owns(host: &impl ProcessHost, current: &str, original: &str) -> bool {
    !current.trim().is_empty()
        && !original.trim().is_empty()
        && (current == original || host.is_continuation(original, current))
}
pub fn session_action_allowed(host: &impl ProcessHost, row: &Checkpoint, caller: &Caller) -> bool {
    if !caller.identified() || caller.sandbox_key != row.owner.sandbox_key {
        return false;
    }
    let task = if row.owner.task_id.is_empty() {
        &row.task_id
    } else {
        &row.owner.task_id
    };
    owns(host, &caller.task_id, task) || owns(host, &caller.session_key, &row.owner.session_key)
}
pub fn resolve_actionable(
    host: &impl ProcessHost,
    rows: &BTreeMap<String, Checkpoint>,
    id: &str,
    caller: &Caller,
) -> Option<String> {
    if !caller.identified() {
        return None;
    }
    let trimmed = id.trim_matches(crate::utils::text::whitespace);
    let query = trimmed.strip_prefix("proc_").unwrap_or(trimmed);
    if query.len() < 4 || !query.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // Only a verbatim full ID wins over a longer prefix match. Never
    // fall through to a different process if the exact row is inaccessible.
    if let Some(row) = rows.get(id).filter(|_| id.starts_with("proc_")) {
        return session_action_allowed(host, row, caller).then(|| id.to_owned());
    }
    let prefix = format!("proc_{query}");
    let mut matches = rows
        .range(prefix.clone()..)
        .take_while(|(k, _)| k.starts_with(&prefix))
        .filter(|(_, v)| v.owner.sandbox_key == caller.sandbox_key);
    let (key, row) = matches.next()?;
    if matches.next().is_some() || !session_action_allowed(host, row, caller) {
        return None;
    }
    Some(key.clone())
}
