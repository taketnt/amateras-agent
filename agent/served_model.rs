use serde_json::{json, Value};
pub fn served_model_from_headers(headers: &Value) -> Option<&str> {
    ["x-litellm-model-id", "x-litellm-model-api-base"]
        .iter()
        .filter_map(|k| super::provider_error_resets::header(headers, k)?.as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
}
pub fn result_model_fields(primary: &str, active: &str, headers: &Value) -> Value {
    let requested = if primary.is_empty() { active } else { primary };
    let served = served_model_from_headers(headers)
        .or_else(|| (requested != active && !active.is_empty()).then_some(active));
    json!({"requested_model":requested,"served_model":served})
}
