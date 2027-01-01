//! The owner holds the routing entry exclusively across persistence and publication.
use crate::persistence::gateway::routing::{RoutingRepository, RoutingResult};
use serde_json::{json, Value};
pub const PROMPT_PIN_VERSION: u64 = 1;
pub fn sanitize_prompt_pin(pin: &Value) -> Option<Value> {
    if pin["version"] != PROMPT_PIN_VERSION
        || pin["context_key"].as_str()?.is_empty()
        || !pin["context_prompt"].is_string()
        || !pin["redact_pii"].is_boolean()
    {
        return None;
    }
    for key in ["channel_prompt", "parent_chat_id"] {
        if !pin[key].is_null() && !pin[key].is_string() {
            return None;
        }
    }
    Some(
        json!({"version":PROMPT_PIN_VERSION,"context_key":pin["context_key"],"context_prompt":pin["context_prompt"],"redact_pii":pin["redact_pii"],"channel_prompt":pin["channel_prompt"],"parent_chat_id":pin["parent_chat_id"]}),
    )
}
fn matches(entry: &Value, expected: Option<&str>) -> bool {
    entry["session_id"]
        .as_str()
        .is_some_and(|id| expected.is_none_or(|e| e == id))
}
pub fn get_prompt_pin(entry: &Value, expected: Option<&str>) -> Option<Value> {
    if !matches(entry, expected) {
        return None;
    }
    sanitize_prompt_pin(&entry["prompt_pin"])
}
pub fn set_prompt_pin(
    repo: &impl RoutingRepository,
    scope: &str,
    key: &str,
    entry: &mut Value,
    pin: &Value,
    expected: Option<&str>,
) -> RoutingResult<bool> {
    let Some(clean) = sanitize_prompt_pin(pin) else {
        return Ok(false);
    };
    if !matches(entry, expected) {
        return Ok(false);
    }
    if entry["prompt_pin"] == clean {
        return Ok(true);
    }
    let mut candidate = entry.clone();
    candidate["prompt_pin"] = clean;
    repo.upsert_routing_entry(key, &candidate.to_string(), scope)?;
    *entry = candidate;
    Ok(true)
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pin {
        channel_prompt,
        context_key,
        context_prompt,
        parent_chat_id,
        redact_pii,
        version,
    }
}
