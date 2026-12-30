//! Shared thresholds for in-memory and persisted activity stamps.
use crate::utils::text::whitespace;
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
    let value = value.unwrap_or_default().trim_matches(whitespace);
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
    let text = value.unwrap_or_default().trim_matches(whitespace);
    if text.chars().nth(ACTIVITY_DESCRIPTION_MAX).is_none() {
        return text.into();
    }
    let mut s: String = text.chars().take(ACTIVITY_DESCRIPTION_MAX - 1).collect();
    s.push('…');
    s
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn activity_limits() {
        use serde_json::json;
        assert!(session_is_active(&Value::Null, &json!(0), 299.99));
        assert!(!session_is_active(&Value::Null, &json!(0), 300.));
        assert!(!session_is_active(&Value::Null, &json!(true), 1.));
        assert!(!session_is_active(&json!(false), &json!(1), 1.));
        let s = "日".repeat(120);
        assert_eq!(bound_activity_description(Some(&format!("\u{1c}{s} "))), s);
        assert_eq!(
            bound_activity_description(Some(&format!("{s}語"))),
            format!("{}…", "日".repeat(119))
        );
        for label in [
            "agent.compression",
            "agent.compression_timeout",
            "agent.compression_cooldown",
            "agent.compression_turnhold",
        ] {
            assert_eq!(
                normalize_activity_provenance(Some(&format!("{label}\u{1f}"))).as_str(),
                label
            );
        }
        assert_eq!(
            normalize_activity_provenance(Some("other")),
            ActivityProvenance::Unknown
        );
    }
}
