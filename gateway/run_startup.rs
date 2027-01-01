//! Buffer messages while the gateway restores persisted sessions.
use super::run_common::ShutdownState;
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
#[derive(Default)]
pub struct Startup {
    pub parked_platforms: HashSet<String>,
    restore_queue: VecDeque<Value>,
}
#[derive(Default)]
pub struct Replay {
    pub delivered: usize,
    pub unavailable: usize,
    pub failed: usize,
}
impl Startup {
    pub fn serving_state(&self) -> &'static str {
        if self.parked_platforms.is_empty() {
            "running"
        } else {
            "degraded"
        }
    }
    pub fn queue_startup_restore_event(&mut self, event: Value) {
        self.restore_queue.push_back(event)
    }
    pub fn drain_startup_restore_queue<E>(
        &mut self,
        mut state: impl FnMut() -> ShutdownState,
        mut handle: impl FnMut(Value) -> Result<bool, E>,
    ) -> Replay {
        let mut result = Replay::default();
        while !state().startup_should_abort() {
            let Some(mut event) = self.restore_queue.pop_front() else {
                break;
            };
            if !event.is_object() {
                result.failed += 1;
                continue;
            }
            event["_amateras_startup_restore_replay"] = Value::Bool(true);
            match handle(event) {
                Ok(true) => result.delivered += 1,
                Ok(false) => result.unavailable += 1,
                Err(_) => result.failed += 1,
            }
        }
        result
    }
    pub fn remaining(&self) -> usize {
        self.restore_queue.len()
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_MAX_ITERATIONS", InputType::Text, None),
        Input::new("AMATERAS_REDACT_SECRETS", InputType::Text, None),
    ]
};

pub fn matches_handoff_shared_chat_types(value: &str) -> bool {
    matches!(
        value,
        "group" | "channel" | "forum" | "room" | "supergroup" | "thread"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        type_field ["type"] || "",
    }
    Row {
        adopted,
        handoff_platform || "",
        last_error || "send_path_degraded",
        needs_marker,
        thread_id,
        title,
    }
    Status {
        running,
        stopping,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        content,
        role,
        timestamp,
        tool_calls,
    }
}

crate::native::inputs::required! {
    Last {
        content,
    }
    Row {
        attempts,
        chat_id,
        content,
        id,
        obligation_id,
        platform,
        profile,
        thread_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Status {
        running_or_stopping ["running", "stopping"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Decision {
        silent,
        timestamp,
    }
    Directory {
        platforms => {},
    }
    Prompt {
        display_kind,
    }
    Row {
        session_key || "",
    }
    Watcher {
        session_id,
    }
}

crate::native::inputs::assign! {
    Info {
        set_next_retry ["next_retry"],
        set_retry_now ["retry_now"] => true,
    }
}

crate::native::inputs::checks! {
    Decision {
        silent_is_true ["silent"] eq => true,
    }
    Last {
        role_is_not_assistant ["role"] ne => "assistant",
    }
    Row {
        has_adopted ["adopted"] truthy,
        has_needs_marker ["needs_marker"] truthy,
    }
    Status {
        has_running ["running"] truthy,
        has_stopping ["stopping"] truthy,
    }
}

crate::native::inputs::normalized! {
    Info {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
    Row {
        handoff_platform_strip_lower ["handoff_platform"] trim_lower false true => "",
    }
}
