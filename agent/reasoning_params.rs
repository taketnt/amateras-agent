//! Local capability evidence only. Absent support never triggers a network probe.
use serde_json::Value;
pub fn unset_reasoning_default(options: &Value) -> Option<&Value> {
    if options["api_mode"] != "chat_completions"
        || options["supports_reasoning"] == false
        || options["ollama_supports_thinking"] == false
    {
        return None;
    }
    options["profile"]
        .get("default_reasoning_config")
        .filter(|v| v.is_object())
}
pub fn effort(options: &Value) -> Option<String> {
    let config = options
        .get("reasoning_config")
        .filter(|v| v.is_object())
        .or_else(|| unset_reasoning_default(options))?;
    if options["provider"] == "lmstudio" {
        return super::lmstudio_reasoning::resolve_lmstudio_effort(
            config,
            options["lmstudio_reasoning_options"]
                .as_array()
                .map_or(&[], Vec::as_slice),
        );
    }
    if options["supports_reasoning"] == false || options["ollama_supports_thinking"] == false {
        return None;
    }
    if config["enabled"] == false {
        return Some("none".into());
    }
    config["effort"]
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "none"
                    | "minimal"
                    | "low"
                    | "medium"
                    | "high"
                    | "xhigh"
                    | "max"
                    | "ultra"
                    | "persistent"
            )
        })
        .map(str::to_owned)
}
