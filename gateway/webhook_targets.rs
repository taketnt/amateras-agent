//! Webhook destination classification. Non-platform markers do not grant send permission.
use serde_json::Value;

pub const BUILTIN_DELIVER_PLATFORMS: [&str; 5] = ["slack", "teams", "line", "google_chat", "a2a"];

pub fn is_known_platform(name: &str) -> bool {
    BUILTIN_DELIVER_PLATFORMS.contains(&name)
}

pub fn is_dispatchable_target(target: &Value) -> bool {
    target
        .as_str()
        .is_some_and(|s| matches!(s, "log" | "github_comment") || is_known_platform(s))
}
