//! Shared thresholds for in-memory and persisted activity stamps.
use serde_json::Value;
pub const ACTIVITY_DESCRIPTION_MAX: usize = 120;
pub const ACTIVE_WINDOW_S: u64 = 300;

pub fn session_is_active(ended_at: &Value, last_active: &Value, now: f64) -> bool {
    ended_at.is_null()
        && last_active
            .as_f64()
            .is_some_and(|last| now - last < ACTIVE_WINDOW_S as f64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityProvenance {
    Unknown,
    AgentCompression,
    AgentCompressionTimeout,
    AgentCompressionCooldown,
    AgentCompressionTurnhold,
}

impl ActivityProvenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::AgentCompression => "agent.compression",
            Self::AgentCompressionTimeout => "agent.compression_timeout",
            Self::AgentCompressionCooldown => "agent.compression_cooldown",
            Self::AgentCompressionTurnhold => "agent.compression_turnhold",
        }
    }
}
pub fn normalize_activity_provenance(value: Option<&str>) -> ActivityProvenance {
    use ActivityProvenance::*;
    let value = value.unwrap_or_default().trim();
    [
        AgentCompression,
        AgentCompressionTimeout,
        AgentCompressionCooldown,
        AgentCompressionTurnhold,
    ]
    .into_iter()
    .find(|kind| kind.as_str() == value)
    .unwrap_or(Unknown)
}
pub fn bound_activity_description(value: Option<&str>) -> String {
    let text = value.unwrap_or_default().trim();
    if text.chars().nth(ACTIVITY_DESCRIPTION_MAX).is_none() {
        return text.into();
    }
    let mut s: String = text.chars().take(ACTIVITY_DESCRIPTION_MAX - 1).collect();
    s.push('…');
    s
}
