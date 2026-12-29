//! Route ordinary incoming replies through the current live controls before
//! busy-input processing. No persistent or global transport state.
use serde_json::{json, Value};
use std::collections::VecDeque;
const CONSUMED_MAX: usize = 512;
#[derive(Default)]
pub struct LiveTurnState {
    pub running: bool,
    pub clarify_pending: bool,
    pub slash_pending: bool,
    pub update_prompt_pending: bool,
}
pub fn may_answer_live_turn(state: &LiveTurnState) -> bool {
    state.running || state.clarify_pending || state.slash_pending || state.update_prompt_pending
}
pub trait LiveTurnRouter {
    fn pending_reply(&mut self, event: &Value) -> Option<String>;
    fn running(&self, event: &Value) -> bool;
    fn busy_approval(&mut self, event: &Value) -> bool;
    fn mute_drops(&self, event: &Value) -> bool;
    fn busy_preempt(&mut self, event: &Value) -> bool;
}
fn replay_key(event: &Value, stopped: bool) -> Option<Value> {
    let id = event.get("message_id")?;
    if id.is_null() || id.as_str() == Some("") {
        return None;
    }
    let source = &event["source"];
    let mut key = vec![
        source["profile"].clone(),
        source["platform"].clone(),
        source["chat_id"].clone(),
        id.clone(),
    ];
    if stopped {
        key.extend([
            source["thread_id"].clone(),
            source["user_id"].clone(),
            event["edit_revision"].clone(),
        ])
    }
    Some(Value::Array(key))
}
#[derive(Default)]
pub struct ConsumedInputs {
    keys: VecDeque<Value>,
}
impl ConsumedInputs {
    fn remember(&mut self, key: Value) {
        if self.keys.contains(&key) {
            return;
        }
        self.keys.push_back(key);
        if self.keys.len() > CONSUMED_MAX {
            self.keys.pop_front();
        }
    }
    pub fn remember_stopped(&mut self, event: &Value) {
        if let Some(key) = replay_key(event, true) {
            self.remember(key)
        }
    }
    pub fn was_consumed(&self, event: &Value) -> bool {
        [false, true]
            .into_iter()
            .any(|s| replay_key(event, s).is_some_and(|k| self.keys.contains(&k)))
    }
    pub fn answers_live_turn(
        &mut self,
        event: &mut Value,
        command: bool,
        router: &mut impl LiveTurnRouter,
    ) -> bool {
        if command
            || !event.is_object()
            || event["internal"] == true
            || event["source"]["is_bot"] == true
        {
            return false;
        }
        if self.was_consumed(event) {
            return true;
        }
        let consumed = if let Some(reply) = router.pending_reply(event) {
            event["_consumer_reply"] = if reply.is_empty() {
                Value::Null
            } else {
                json!(reply)
            };
            true
        } else {
            let running = router.running(event);
            running && router.busy_approval(event)
                || router.mute_drops(event)
                || running && router.busy_preempt(event)
        };
        if consumed {
            if let Some(key) = replay_key(event, false) {
                self.remember(key)
            }
        }
        consumed
    }
}
