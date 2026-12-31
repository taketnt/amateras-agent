//! Resolve notice routes without dispatching messages.
use super::run_shutdown_home_notice::{Channel, Target};
use serde_json::Value;
use std::{sync::mpsc, thread, time::Duration};

pub fn session_end_messages(
    messages: Vec<String>,
    source: Option<Channel>,
    session_key: Option<&str>,
    lookup: impl FnOnce(&str) -> Option<Channel>,
) -> Vec<(Target, String)> {
    if messages.is_empty() {
        return vec![];
    }
    let Some(channel) = source.or_else(|| session_key.and_then(lookup)) else {
        return vec![];
    };
    if !channel.adapter_ready || !channel.notice_allowed {
        return vec![];
    }
    messages
        .into_iter()
        .map(|message| (channel.target.clone(), message))
        .collect()
}

pub struct Hook {
    pub session_key: Option<String>,
    pub args: Value,
}
fn invoke(
    name: &'static str,
    hook: Hook,
    timeout: Duration,
    handler: impl FnOnce(&'static str, Hook) -> Result<Vec<String>, String> + Send + 'static,
) -> Result<Vec<String>, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _ = tx.send(handler(name, hook));
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(timeout).map_err(|e| e.to_string())?
}
pub fn reset_session_off_loop(
    hook: Hook,
    timeout: Duration,
    handler: impl FnOnce(&'static str, Hook) -> Result<Vec<String>, String> + Send + 'static,
) -> Result<(), String> {
    invoke("on_session_reset", hook, timeout, handler).map(|_| ())
}
pub fn finalize_session_off_loop(
    hook: Hook,
    timeout: Duration,
    handler: impl FnOnce(&'static str, Hook) -> Result<Vec<String>, String> + Send + 'static,
) -> Vec<String> {
    invoke("finalize_session", hook, timeout, handler).unwrap_or_default()
}

crate::native::inputs::fields! {
    Kwargs {
        old_session_id,
    }
}
