//! Gemini effort mapping for the explicitly selected Vertex provider.
use serde_json::{json, Value};
pub fn bare_gemini_model_id(model: &str) -> &str {
    let name = model.trim();
    if let Some((prefix, rest)) = name.split_once('/') {
        if (prefix.eq_ignore_ascii_case("google") || prefix.eq_ignore_ascii_case("gemini"))
            && !rest.trim().is_empty()
        {
            return rest.trim();
        }
    }
    name
}
pub fn gemini_top_thinking_level(model: &str, reasoning: &Value, mut config: Value) -> Value {
    let name = bare_gemini_model_id(model).to_ascii_lowercase();
    let effort = reasoning["effort"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if [
        "gemini-4-hydrogen",
        "gemini-4-neon",
        "gemini-helium",
        "gemini-4-helium",
    ]
    .iter()
    .any(|&m| name.starts_with(m))
        && matches!(effort.as_str(), "xhigh" | "max" | "ultra" | "persistent")
        && config["thinkingLevel"] == "high"
    {
        config["thinkingLevel"] = json!("xhigh");
    }
    config
}
pub fn gemini_thinking_config(model: &str, reasoning: &Value) -> Option<Value> {
    let raw = super::gemini_model_family::build_gemini_thinking_config(model, reasoning)?;
    Some(gemini_top_thinking_level(model, reasoning, raw))
}
