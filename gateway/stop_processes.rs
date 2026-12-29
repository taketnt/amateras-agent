//! Freeze a chat's visible process generations without consuming output or signalling.
use crate::{
    terminal_backends::{
        hosted_scope::sandbox_visible,
        process_registry::{ProcessHost, ProcessKey, ProcessRegistry},
        terminal_scope::TerminalScope,
    },
    tools::process_registry_access::{session_action_allowed, Caller},
};
use serde_json::Value;
use std::collections::BTreeSet;
#[derive(Clone)]
pub struct StopRequest {
    pub key: ProcessKey,
    pub source: &'static str,
    pub consume_output: bool,
    pub retry_scope_only: bool,
}
pub fn chat_process_ids<H: ProcessHost>(
    registry: &ProcessRegistry<H>,
    scope: &TerminalScope,
    caller: &Caller,
    sessions: &[String],
    conversations: &[String],
    scope_pending: impl Fn(&ProcessKey) -> bool,
) -> Vec<ProcessKey> {
    let keys: BTreeSet<_> = sessions
        .iter()
        .chain(conversations)
        .filter(|s| !s.trim().is_empty())
        .map(String::as_str)
        .collect();
    registry
        .rows
        .values()
        .filter(|row| {
            keys.contains(row.owner.session_key.as_str())
                && sandbox_visible(scope, &row.owner.sandbox_key)
                && session_action_allowed(&registry.host, row, caller)
                && (row.running() || scope_pending(&row.key))
        })
        .map(|row| row.key.clone())
        .collect()
}
/// Recheck ownership, generation and exit state at the point of handoff.
/// The host must use the exact process handle and reject stale generations.
pub fn stop_chat_processes<H: ProcessHost>(
    registry: &ProcessRegistry<H>,
    scope: &TerminalScope,
    caller: &Caller,
    ids: &[ProcessKey],
    scope_pending: impl Fn(&ProcessKey) -> bool,
) -> Vec<StopRequest> {
    let mut seen = BTreeSet::new();
    ids.iter()
        .filter_map(|key| {
            let row = registry.rows.get(&key.id)?;
            if &row.key != key
                || !sandbox_visible(scope, &row.owner.sandbox_key)
                || !session_action_allowed(&registry.host, row, caller)
                || (!row.running() && !scope_pending(key))
                || !seen.insert(&key.id)
            {
                return None;
            }
            Some(StopRequest {
                key: key.clone(),
                source: "gateway.stop",
                consume_output: false,
                retry_scope_only: !row.running(),
            })
        })
        .collect()
}
pub fn count_stopped(requests: &[StopRequest], outcomes: &[(ProcessKey, Value)]) -> usize {
    requests
        .iter()
        .filter(|request| {
            outcomes.iter().any(|(key, v)| {
                *key == request.key
                    && matches!(v["status"].as_str(), Some("killed" | "already_exited"))
                    && v.get("scope_stop_failed").is_none()
            })
        })
        .count()
}
pub fn stopped_reply(text: &str, count: usize, localize: impl FnOnce(usize) -> String) -> String {
    if count == 0 {
        text.to_string()
    } else {
        format!("{text}\n{}", localize(count))
    }
}
