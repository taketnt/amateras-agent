//! Acknowledge only real inbound follow-ups, with a paired start and completion.
use super::turn_context::TurnContext;
use crate::approval::{
    clarify_gateway::ClarifyGateway,
    schedule_card::{is_optional_card, Card},
};
use serde_json::Value;
use std::collections::HashSet;
pub const EVICTED: &str = "Session ended while the turn was running";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessingOutcome {
    Success,
    Cancelled,
    Failure,
}
pub fn followup_processing_hooks_apply(overrides_start: bool, event: Option<&Value>) -> bool {
    fn truthy(v: &Value) -> bool {
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64() != Some(0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(m) => !m.is_empty(),
        }
    }
    overrides_start && event.is_some_and(|v| truthy(&v["message_id"]) || truthy(&v["raw_message"]))
}
pub fn followup_cancel_outcome(current: Option<u64>, expected: &HashSet<u64>) -> ProcessingOutcome {
    if current.is_some_and(|t| expected.contains(&t)) {
        ProcessingOutcome::Cancelled
    } else {
        ProcessingOutcome::Failure
    }
}
pub struct FollowupAck<'a> {
    event: &'a Value,
}
impl<'a> FollowupAck<'a> {
    pub fn start(
        overrides_start: bool,
        event: Option<&'a Value>,
        notify: impl FnOnce(&Value),
    ) -> Option<Self> {
        if !followup_processing_hooks_apply(overrides_start, event) {
            return None;
        }
        let event = event?;
        notify(event);
        Some(Self { event })
    }
    pub fn finish(
        self,
        outcome: ProcessingOutcome,
        notify: impl FnOnce(&Value, ProcessingOutcome),
    ) {
        notify(self.event, outcome)
    }
    pub fn close_superseded_followup<T>(
        self,
        result: T,
        notify: impl FnOnce(&Value, ProcessingOutcome),
    ) -> T {
        self.finish(ProcessingOutcome::Cancelled, notify);
        result
    }
}
/// The queue is held exclusively by the caller. Detached owners retain their waits.
pub fn withdraw_abandoned_prompts(
    key: &str,
    cause: &str,
    clarify: &ClarifyGateway,
    queue: &mut Vec<Card>,
    dispatch_owned: &HashSet<String>,
    retire_notifier: impl FnOnce(&str),
    mut withdraw: impl FnMut(&str, &str) -> bool,
) -> usize {
    retire_notifier(key);
    let mut count = clarify.clear_session(key);
    let mut required = false;
    queue.retain(|card| {
        let Some(id) = card.data["request_id"].as_str().filter(|s| !s.is_empty()) else {
            return true;
        };
        if dispatch_owned.contains(id) || !withdraw(id, cause) {
            return true;
        }
        required |= !is_optional_card(&card.data);
        count += 1;
        false
    });
    if required {
        for card in queue {
            card.name_required = is_optional_card(&card.data)
        }
    }
    count
}
/// All operations run on the owner loop. The host compares generation under its slot lock.
pub trait AbandonedTurnHost {
    fn cancel_senders(&mut self);
    fn interrupt_owned_agent(&mut self, reason: &str);
    fn withdraw_if_current(&mut self, key: &str, generation: i64, reason: &str);
    fn release_if_current(&mut self, key: &str, generation: i64) -> bool;
    fn evict_if_released(&mut self, key: &str, generation: i64);
    fn abort_unfinished_speech(&mut self);
}
pub fn cancel_abandoned_tasks(ctx: &TurnContext, host: &mut impl AbandonedTurnHost) {
    ctx.abandon();
    let (key, generation) = (ctx.session_key(), ctx.generation());
    host.cancel_senders();
    host.interrupt_owned_agent(EVICTED);
    host.withdraw_if_current(key, generation, EVICTED);
    if host.release_if_current(key, generation) {
        host.evict_if_released(key, generation)
    }
    host.abort_unfinished_speech();
}
