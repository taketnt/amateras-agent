//! One deadline per finite turn, shared by all completion rounds.
use serde_json::Value;
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct FiniteTurn {
    pub rounds: usize,
    pub deadline: Option<Instant>,
    pub timed_out: bool,
}

pub fn owned_completion_texts(
    queue: &mut VecDeque<Value>,
    owner: &str,
    consumed: &mut HashSet<String>,
    mut skip: impl FnMut(&str) -> bool,
    mut render: impl FnMut(&Value) -> Option<String>,
) -> Vec<String> {
    let mut texts = Vec::new();
    queue.retain(|e| {
        if e.get("type").is_some_and(|v| v != "completion") || e["owner_task_id"] != owner {
            return true;
        }
        let id = e["session_id"].as_str().unwrap_or_default();
        if !id.is_empty() && (consumed.contains(id) || skip(id)) {
            return false;
        }
        consumed.insert(id.into());
        if let Some(text) = render(e).filter(|s| !s.is_empty()) {
            texts.push(text);
        }
        false
    });
    texts
}
pub trait CompletionHost {
    fn enabled(&self) -> bool;
    /// Checks model-call budget, interrupt state, and review input budget.
    fn can_continue_turn(&self) -> bool;
    fn hold_owned_processes(&mut self, owner: &str);
    fn awaits_notification(&self, owner: &str) -> bool;
    fn drain_owned(&mut self, owner: &str) -> Vec<String>;
    fn completion_wait(&self) -> Duration;
    fn remaining_budget(&self) -> Option<Duration>;
    /// Wait for the first completion with activity heartbeat; return timed-out ids.
    fn wait_first(&mut self, owner: &str, timeout: Duration) -> Vec<String>;
    fn diagnostic(&mut self, text: &str);
}
pub fn finite_completion_note(
    host: &mut impl CompletionHost,
    state: &mut FiniteTurn,
    owner: Option<&str>,
) -> Option<String> {
    let owner = owner.filter(|v| !v.is_empty())?;
    if state.rounds >= 8 || !host.enabled() || !host.can_continue_turn() {
        return None;
    }
    host.hold_owned_processes(owner);
    if !host.awaits_notification(owner) {
        return None;
    }
    state.rounds += 1;
    let texts = host.drain_owned(owner);
    if !texts.is_empty() {
        return Some(texts.join("\n\n"));
    }
    let now = Instant::now();
    let deadline = state.deadline.get_or_insert_with(|| {
        let wait = host
            .completion_wait()
            .min(host.remaining_budget().unwrap_or(Duration::MAX));
        now.checked_add(wait).unwrap_or(now)
    });
    let timeout = deadline.saturating_duration_since(now);
    host.diagnostic("⏳ Waiting for background process completion before ending this one-shot run");
    let pending = host.wait_first(owner, timeout);
    if !host.can_continue_turn() {
        return None;
    }
    let texts = host.drain_owned(owner);
    if !texts.is_empty() {
        return Some(texts.join("\n\n"));
    }
    if pending.is_empty() || state.timed_out {
        return None;
    }
    state.timed_out = true;
    Some(format!("[IMPORTANT: this is a one-shot run: it ends when you give your final answer, and these background processes are still running after a {:.0}s wait: {}. Their results will NOT reach you after that. Block on one with process_manage(action=\"wait\", session_id=..., timeout=...), kill the ones you no longer need, or give your final answer without them.]",timeout.as_secs_f64(),pending.join(", ")))
}

pub const MAX_ROUNDS: usize = 8;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Evt {
        owner_task_id || "",
        type_field ["type"] => "completion",
    }
}

crate::native::inputs::required! {
    Waited {
        timed_out,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Evt {
        session_id || "",
    }
    Waited {
        timed_out,
    }
}

crate::native::inputs::checks! {
    Waited {
        has_timed_out ["timed_out"] truthy,
    }
}
