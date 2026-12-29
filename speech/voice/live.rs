use super::live_policy::realtime_instructions;
use serde_json::{json, Value};
pub const DEFAULT_LIVE_MODEL: &str = "gpt-live-1.1";
pub const DEFAULT_LIVE_VOICE: &str = "cedar";
pub fn live_model(section: &Value, subscription: bool) -> &str {
    if subscription {
        "gpt-live-1.1-codex"
    } else {
        section["model"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_LIVE_MODEL)
    }
}
/// In-memory configuration only. History must be the host's approved, sanitized view.
pub fn build_session_config(section: &Value, history: &Value, subscription: bool) -> Value {
    let voice = section["voice"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LIVE_VOICE);
    let param = if voice.starts_with("voice_") {
        json!({"id":voice})
    } else {
        json!(voice)
    };
    let mut out = json!({"model":live_model(section,subscription),"instructions":realtime_instructions(section,&Value::Null),
        "audio":{"output":{"voice":param}},"delegation":{"type":"client"}});
    if let Some(items) = history.as_array().filter(|a| !a.is_empty()) {
        out["input"] = json!(items);
    }
    out
}
