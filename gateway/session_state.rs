//! State lifetimes are independent. Ending a turn keeps outstanding leases and retired agents.
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};
#[derive(Default)]
pub struct TurnState {
    pub agent: Option<Value>,
    pub event: Option<Arc<Value>>,
    pub ctx: Option<Value>,
    pub follow_up_event: Option<Arc<Value>>,
    pub started_ts: f64,
    pub lease: Option<Value>,
    pub busy_ack_ts: f64,
    pub setup_stop: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    pub lease_tokens: HashMap<u64, Value>,
    pub retired_agents: Vec<Value>,
}
impl TurnState {
    pub fn running_event(&self) -> Option<&Value> {
        self.follow_up_event.as_deref().or(self.event.as_deref())
    }
    pub fn running_follow_up<R>(
        &mut self,
        event: Arc<Value>,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = self.follow_up_event.replace(event.clone());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(self)));
        if self
            .follow_up_event
            .as_ref()
            .is_some_and(|e| Arc::ptr_eq(e, &event))
        {
            self.follow_up_event = previous
        }
        match result {
            Ok(v) => v,
            Err(e) => std::panic::resume_unwind(e),
        }
    }
    pub fn clear(&mut self) {
        *self = Self {
            lease_tokens: std::mem::take(&mut self.lease_tokens),
            retired_agents: std::mem::take(&mut self.retired_agents),
            ..Self::default()
        }
    }
}
#[derive(Default)]
pub struct ConversationState {
    pub model_override: Option<Value>,
    pub one_turn_restore: Option<Value>,
    pub reasoning_override: Option<Value>,
    pub service_tier_override: Option<Value>,
    pub last_resolved_model: String,
    pub queued_events: VecDeque<Value>,
    pub sidecar_notes: Vec<String>,
    pub ephemeral_pin: Option<Vec<Value>>,
    pub channel_pin: Option<(Option<String>, Option<String>)>,
    pub vc_last: Option<String>,
}
impl ConversationState {
    pub fn clear(&mut self) {
        *self = Self::default()
    }
}
#[derive(Default)]
pub struct PersistentState {
    pub approvals: Option<Value>,
    pub update_prompt_pending: bool,
    pub native_image_paths: Vec<String>,
    pub native_media: HashMap<String, Value>,
    pub pending_command_text: Option<String>,
    pub run_generation: u64,
    pub hygiene_failure_streak: u64,
    pub exhaustion_replayed: Option<String>,
}
#[derive(Default)]
pub struct SessionState {
    pub turn: TurnState,
    pub conversation: ConversationState,
    pub persistent: PersistentState,
}
pub struct SessionFieldView<'a, T> {
    pub sessions: &'a mut HashMap<String, SessionState>,
    pub field: fn(&mut SessionState) -> &mut Option<T>,
}
impl<T> SessionFieldView<'_, T> {
    pub fn get(&mut self, key: &str) -> Option<&T> {
        (self.field)(self.sessions.get_mut(key)?).as_ref()
    }
    pub fn insert(&mut self, key: String, value: T) -> Option<T> {
        (self.field)(self.sessions.entry(key).or_default()).replace(value)
    }
    pub fn remove(&mut self, key: &str) -> Option<T> {
        (self.field)(self.sessions.get_mut(key)?).take()
    }
    pub fn clear(&mut self) {
        for state in self.sessions.values_mut() {
            (self.field)(state).take();
        }
    }
    pub fn replace(&mut self, values: impl IntoIterator<Item = (String, T)>) {
        self.clear();
        for (key, value) in values {
            self.insert(key, value);
        }
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    PersistentState {
        approvals => null,
        update_prompt_pending => false,
        native_image_paths => [],
        native_media => {},
        pending_command_text => null,
        run_generation => 0,
        hygiene_failure_streak => 0,
        exhaustion_replayed => null,
    }
}

impl PersistentState {
    pub fn owns_hygiene_attempt(&self, generation: u64) -> bool {
        self.run_generation == generation
    }
    pub fn next_hygiene_failure(&self) -> u64 {
        self.hygiene_failure_streak.saturating_add(1)
    }
}
