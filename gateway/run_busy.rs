//! Busy turn input routing and queue ownership, with no automatic approvals.
use super::session_state::SessionState;
use serde_json::{json, Value};

pub const MAX_PENDING: usize = 32;
pub fn strip_slot<'a>(text: &'a str, slot: &str) -> Option<&'a str> {
    let rem = text.strip_prefix(slot)?;
    if rem.is_empty() {
        Some(rem)
    } else {
        rem.strip_prefix(':')
    }
}
pub fn same_chat_key_slots<'a>(
    key: &'a str,
    prefix: &str,
    chat: &str,
    scope: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let (kind, rem) = key.strip_prefix(prefix)?.split_once(':')?;
    let tail = scope
        .filter(|s| !s.is_empty())
        .and_then(|s| strip_slot(rem, &format!("{s}:{chat}")))
        .or_else(|| strip_slot(rem, chat))?;
    Some((kind, tail))
}
fn mergeable(a: &Value, b: &Value) -> bool {
    let types = [
        a["message_type"].as_str().unwrap_or("text"),
        b["message_type"].as_str().unwrap_or("text"),
    ];
    types.contains(&"photo")
        && types.iter().all(|t| matches!(*t, "text" | "photo"))
        && [
            "internal",
            "inherit_channel_pin",
            "allow_gateway_control",
            "source",
            "reply_to_message_id",
            "reply_to_text",
            "_reply_private",
        ]
        .iter()
        .all(|k| a[*k] == b[*k])
        && [
            "amateras_plugin_id",
            "amateras_plugin_injection",
            "gateway_session_key",
            "gateway_session_id",
            "gateway_session_strict",
            "gateway_proven_session_id",
            "notification_category",
            "private_to",
            "requester_user_id",
        ]
        .iter()
        .all(|k| a["metadata"][*k] == b["metadata"][*k])
}
fn goal(event: &Value) -> bool {
    event["_goal_round"].as_str().is_some_and(|s| !s.is_empty())
        || event["text"]
            .as_str()
            .or_else(|| event.as_str())
            .is_some_and(|s| s.starts_with("[Continuing toward your standing goal]\nGoal:"))
}
#[derive(Debug, Eq, PartialEq)]
pub enum Enqueued {
    Queued,
    Merged,
    Full,
    Invalid,
}
pub struct BusyQueue<'a> {
    pub state: &'a mut SessionState,
    pub pending: &'a mut Option<Value>,
}
impl BusyQueue<'_> {
    pub fn depth(&self) -> usize {
        self.pending.is_some() as usize + self.state.conversation.queued_events.len()
    }
    pub fn enqueue(&mut self, mut e: Value, merge: bool) -> Enqueued {
        if !e.is_object() {
            return Enqueued::Invalid;
        }
        if let Some(head) = self
            .pending
            .as_mut()
            .filter(|head| merge && mergeable(head, &e))
        {
            let a = head["text"].as_str().unwrap_or("");
            let b = e["text"].as_str().unwrap_or("");
            let joined = [a, b]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            head["text"] = json!(joined);
            head["message_type"] = json!("photo");
            for key in ["media_urls", "media_types"] {
                let mut values = head[key].as_array().cloned().unwrap_or_default();
                if let Some(items) = e[key].as_array() {
                    values.extend(items.iter().cloned());
                }
                head[key] = Value::Array(values);
            }
            return Enqueued::Merged;
        }
        if self.depth() >= MAX_PENDING {
            return Enqueued::Full;
        }
        e["_gateway_accepted"] = json!(true);
        e["_mute_exempt"] = json!(true);
        let queue = &mut self.state.conversation.queued_events;
        if self.pending.is_none() {
            *self.pending = queue.pop_front();
        }
        if self.pending.is_some() {
            queue.push_back(e);
        } else {
            *self.pending = Some(e);
        }
        Enqueued::Queued
    }
    pub fn take(&mut self) -> Option<Value> {
        let queue = &mut self.state.conversation.queued_events;
        let current = self.pending.take().or_else(|| queue.pop_front());
        *self.pending = queue.pop_front();
        current
    }
    pub fn requeue_front(&mut self, event: Value) {
        if let Some(prior) = self.pending.replace(event) {
            self.state.conversation.queued_events.push_front(prior);
        }
    }
    pub fn check_followup(&mut self, event: Value, generation: u64) -> Option<Value> {
        if generation == self.state.persistent.run_generation {
            return Some(event);
        }
        if event["internal"] == true {
            self.requeue_front(event);
        }
        None
    }
    pub fn clear_goal_continuations(&mut self) -> usize {
        let count = self.depth();
        if self.pending.as_ref().is_some_and(goal) {
            self.pending.take();
        }
        let queue = &mut self.state.conversation.queued_events;
        queue.retain(|v| !goal(v));
        if self.pending.is_none() {
            *self.pending = queue.pop_front();
        }
        count - self.depth()
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Queue,
    Steer,
    Interrupt,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Queue,
    Steer,
    Redirect,
    Interrupt,
    Reject,
}
pub struct Busy {
    pub mode: Mode,
    pub draining: bool,
    pub restart: bool,
    pub subagents: bool,
    pub compression: Option<bool>,
    pub agent_live: bool,
    pub redirect_supported: bool,
    pub all_voice: bool,
}
impl Busy {
    pub fn decide(
        &self,
        event: &Value,
        authorized: bool,
        mut receive: impl FnMut(&str, &Value) -> bool,
    ) -> Decision {
        if !authorized {
            return Decision::Reject;
        }
        if self.draining {
            return if self.restart && matches!(self.mode, Mode::Queue | Mode::Steer) {
                Decision::Queue
            } else {
                Decision::Reject
            };
        }
        let plain = event["message_type"] == "text"
            && ["media_urls", "media_types"]
                .iter()
                .all(|k| event[*k].as_array().is_none_or(Vec::is_empty));
        match self.mode {
            Mode::Steer
                if self.agent_live && (plain || self.all_voice) && receive("steer", event) =>
            {
                Decision::Steer
            }
            Mode::Interrupt if self.subagents || self.compression != Some(false) => Decision::Queue,
            Mode::Interrupt
                if plain
                    && self.agent_live
                    && self.redirect_supported
                    && receive("redirect", event) =>
            {
                Decision::Redirect
            }
            Mode::Interrupt => Decision::Interrupt,
            _ => Decision::Queue,
        }
    }
}
pub fn claim_slot(
    state: &mut SessionState,
    key: &str,
    active: usize,
    cap: Option<usize>,
    acquire: impl FnOnce(&str) -> Result<Value, String>,
) -> Result<Option<u64>, String> {
    if state.turn.agent.is_some() || state.turn.lease.is_some() {
        return Ok(None);
    }
    if cap.is_some_and(|n| n > 0 && active >= n) {
        return Err("session_limit".into());
    }
    let generation = state
        .persistent
        .run_generation
        .checked_add(1)
        .ok_or("generation_overflow")?;
    let lease = acquire(key)?;
    if lease.is_null() {
        return Err("missing_session_slot".into());
    }
    state.turn.lease = Some(lease);
    state.persistent.run_generation = generation;
    Ok(Some(generation))
}
pub fn slash_route(
    policy: &str,
    handler: Option<&str>,
    allowed: bool,
    registered: bool,
) -> &'static str {
    if !allowed || !registered {
        return "reject";
    }
    if handler.is_some_and(|h| !h.is_empty()) {
        return "special";
    }
    match policy {
        "dispatch" | "interrupt_then_dispatch" => "plain",
        _ => "reject",
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_GATEWAY_BUSY_ACK_ENABLED", InputType::Flag, None),
        Input::new(
            "AMATERAS_GATEWAY_BUSY_STEER_ACK_ENABLED",
            InputType::Flag,
            None,
        ),
    ]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        platform,
        requested_at,
        transport_profile,
        update_id,
    }
    Result {
        compression_exhausted,
        failure_reason,
        pending_steer || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Summary {
        api_call_count => 0,
        current_tool,
        max_iterations => 0,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        compression_exhausted_or_failure_reason ["compression_exhausted", "failure_reason"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Captured {
        result,
    }
}

crate::native::inputs::assign! {
    Result {
        set_pending_steer ["pending_steer"],
    }
}

crate::native::inputs::checks! {
    Data {
        platform_is_not_telegram ["platform"] ne => "telegram",
    }
    Result {
        failure_reason_is_content_policy_blocked ["failure_reason"] eq => "content_policy_blocked",
    }
    Summary {
        has_current_tool ["current_tool"] truthy,
    }
}
