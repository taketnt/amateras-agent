//! Immutable per-turn presentation. Nested turns and worker threads get independent snapshots.
use crate::gateway::{display_config::DisplayConfig, warning_notifications};
use serde_json::Value;
use std::sync::Arc;

pub const FREEFORM_EVENTS: &[&str] = &[
    "message.start",
    "message.delta",
    "message.interim",
    "message.complete",
    "reasoning.delta",
    "thinking.delta",
    "status.update",
    "notification.show",
    "tool.start",
    "tool.complete",
    "tool.generating",
    "error",
    "reaction",
];
pub const PRESENTATION_CALLBACKS: &[&str] = &[
    "stream_delta_callback",
    "interim_assistant_callback",
    "clarify_context_callback",
    "reasoning_callback",
    "tool_progress_callback",
    "tool_start_callback",
    "tool_complete_callback",
    "tool_gen_callback",
    "reaction_callback",
];

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

pub fn diagnostic_process_event(event: &Value) -> bool {
    truthy(&event["task_failure_notice"])
        || matches!(
            event["type"].as_str(),
            Some("watch_disabled" | "watch_overflow_tripped" | "watch_overflow_released")
        )
}

pub fn notification_config_snapshot(loader: impl FnOnce() -> Value) -> Arc<Value> {
    Arc::new(loader())
}

#[derive(Clone)]
pub struct Presentation {
    config: Arc<Value>,
    platform: Arc<str>,
    muted_surface: Option<Arc<str>>,
    suppress_status: bool,
    mute_reply: bool,
}

impl Presentation {
    pub fn new(config: Arc<Value>, platform: &str) -> Self {
        Self {
            config,
            platform: platform.into(),
            muted_surface: None,
            suppress_status: false,
            mute_reply: false,
        }
    }
    pub fn with_output_flags(mut self, suppress_status: bool, mute_reply: bool) -> Self {
        self.suppress_status = suppress_status;
        self.mute_reply = mute_reply;
        self
    }
    pub fn notification_policy_snapshot(&self, platform: &str, config: Arc<Value>) -> Self {
        Self {
            config,
            platform: platform.into(),
            ..self.clone()
        }
    }
    pub fn diagnostic_wake_muted(&self, event: &Value, tier: &str, overrides: &Value) -> bool {
        let display = DisplayConfig {
            config: &self.config,
            platform: &self.platform,
            tier,
            overrides,
        };
        warning_notifications::diagnostic_wake_muted(event, &display)
    }
    pub fn notification_turn(&self, muted: bool, session_id: &str) -> Self {
        if !muted {
            return self.clone();
        }
        Self {
            muted_surface: Some(session_id.into()),
            suppress_status: true,
            mute_reply: true,
            ..self.clone()
        }
    }
    pub fn event_presentation_muted(&self, event: &str, session_id: &str) -> bool {
        self.muted_surface.as_deref() == Some(session_id) && FREEFORM_EVENTS.contains(&event)
    }
    pub fn callback_enabled(&self, name: &str) -> bool {
        self.muted_surface.is_none() || !PRESENTATION_CALLBACKS.contains(&name)
    }
    pub fn suppress_status_output(&self) -> bool {
        self.suppress_status
    }
    pub fn mute_notification_reply(&self) -> bool {
        self.mute_reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn muted_turn_keeps_controls_and_other_sessions_live() {
        let root = Presentation::new(notification_config_snapshot(|| json!({})), "slack");
        let inner = root.notification_turn(true, "first");
        assert!(inner.event_presentation_muted("message.delta", "first"));
        assert!(!inner.event_presentation_muted("message.delta", "second"));
        for kind in ["approval.request", "clarify.request", "notification.clear"] {
            assert!(!inner.event_presentation_muted(kind, "first"));
        }
        assert!(!inner.callback_enabled("reaction_callback"));
        assert!(inner.callback_enabled("approval_callback"));
        assert!(inner
            .notification_turn(false, "second")
            .event_presentation_muted("error", "first"));
        assert!(!root.suppress_status_output());
        assert!(root.callback_enabled("reaction_callback"));
        assert!(diagnostic_process_event(
            &json!({"type":"watch_overflow_released"})
        ));
        assert!(!diagnostic_process_event(
            &json!({"type":"complete","task_failure_notice":[]})
        ));
    }
}
