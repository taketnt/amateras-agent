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
    effort_for_model(options, options["model"].as_str().unwrap_or_default())
}
pub fn effort_for_model(options: &Value, model: &str) -> Option<String> {
    let configured = crate::amateras_constants::resolve_reasoning_config(&options["config"], model);
    let config = options
        .get("reasoning_config")
        .filter(|v| v.is_object())
        .or(configured.as_ref())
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

pub const PROBE_TTL_S: usize = 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Caps {
        supports_reasoning,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ApiMsg {
        tool_calls,
    }
}

crate::native::inputs::assign! {
    ApiMsg {
        set_tool_calls ["tool_calls"],
    }
}
