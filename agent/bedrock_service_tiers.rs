use serde_json::{json, Value};
pub fn bedrock_fast_mode_overrides(model: &str, base_url: &str, tier: &str) -> Option<Value> {
    (model == "openai.gpt-6.1-sol"
        && tier == "ultrafast"
        && base_url.trim_end_matches('/') == "https://bedrock-mantle.us-east-1.api.aws/openai/v1")
        .then(|| json!({"service_tier":"ultrafast"}))
}
