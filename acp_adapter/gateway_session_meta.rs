//! Public ACP metadata for the attached gateway session.
use serde_json::{json, Value};
pub const COMMANDS: [(&str, &str, &str); 14] = [
    ("help", "List commands", ""),
    ("model", "Show or switch models", "model name"),
    ("tools", "List available tools", ""),
    ("context", "Show context usage", ""),
    ("reset", "Clear conversation history", ""),
    ("compress", "Compress conversation context", ""),
    ("steer", "Guide the active turn", "guidance"),
    ("queue", "Queue a prompt", "prompt"),
    ("usage", "Show token usage", ""),
    ("status", "Show session and model status", ""),
    ("version", "Show Amateras version", ""),
    ("title", "Show or set the session title", "new title"),
    ("undo", "Remove the last N user turns", "number of turns"),
    ("retry", "Retry the last user message", ""),
];
pub fn available_commands_update() -> Value {
    let commands: Vec<_> = COMMANDS
        .iter()
        .map(|&(name, description, hint)| {
            let mut item = json!({"name":name,"description":description});
            if !hint.is_empty() {
                item["input"] = json!({"hint":hint});
            }
            item
        })
        .collect();
    json!({"sessionUpdate":"available_commands_update","availableCommands":commands})
}
pub fn help_text() -> String {
    let mut lines = vec!["Available commands:".into(), String::new()];
    for (name, description, _) in COMMANDS {
        lines.push(format!("  /{name:10}  {description}"));
    }
    lines.join("\n")
}
const MODES: [(&str, &str, &str); 3] = [
    ("default", "ask", "Default"),
    ("accept_edits", "workspace_session", "Accept Edits"),
    ("dont_ask", "session", "Don't Ask"),
];
pub fn current_mode(info: &Value) -> &'static str {
    MODES
        .into_iter()
        .find(|m| info["edit_approval_policy"] == m.1)
        .map(|m| m.0)
        .unwrap_or("default")
}
pub fn session_modes(info: &Value) -> Value {
    let modes: Vec<_> = MODES
        .into_iter()
        .map(|(id, _, name)| json!({"id":id,"name":name}))
        .collect();
    json!({"currentModeId":current_mode(info),"availableModes":modes})
}
pub fn config_options(
    models: &Value,
    info: &Value,
    levels: &[String],
    speed: &Value,
) -> Vec<Value> {
    let select = |id: &str, name: &str, category: &str, current: &str, options: Vec<Value>| {
        json!({
            "id":id,"name":name,"type":"select","category":category,"currentValue":current,"options":options
        })
    };
    let mode = current_mode(info);
    let policy = MODES
        .into_iter()
        .find(|m| m.0 == mode)
        .map(|m| m.1)
        .unwrap_or("ask");
    let options = MODES
        .into_iter()
        .map(|(_, value, name)| json!({"value":value,"name":name}))
        .collect();
    let mut result = vec![select(
        "edit_approval_policy",
        "Edits",
        "mode",
        policy,
        options,
    )];
    if let Some(current) = models["currentModelId"].as_str() {
        let names = models["availableModels"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| json!({"value":m["modelId"],"name":m["name"]}))
            .collect();
        result.push(select("model", "Model", "model", current, names));
    }
    let effort = info["reasoning_effort"]
        .as_str()
        .filter(|s| levels.iter().any(|l| l.as_str() == *s))
        .unwrap_or("default");
    let mut values = levels.to_vec();
    if effort == "default" && !values.iter().any(|s| s == "default") {
        values.insert(0, "default".into());
    }
    result.push(select(
        "reasoning_effort",
        "Reasoning effort",
        "thought_level",
        effort,
        values.iter().map(|v| json!({"value":v,"name":v})).collect(),
    ));
    if let (Some(current), Some(options)) = (speed["value"].as_str(), speed["options"].as_array()) {
        let mut choices: Vec<_> = options
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|s| {
                let name = match s {
                    "fast" => "Fast",
                    "normal" => "Normal",
                    "auto" => "Auto",
                    "cold" => "Cold",
                    "ultrafast" => "Ultrafast",
                    _ => return None,
                };
                Some(json!({"value":s,"name":name}))
            })
            .collect();
        if !choices.is_empty() {
            if !choices.iter().any(|v| v["value"] == current) {
                choices.push(json!({"value":current,"name":format!("{current} (unavailable on this route)")}));
            }
            result.push(select(
                "service_tier",
                "Service tier",
                "other",
                current,
                choices,
            ));
        }
    }
    result
}
pub fn usage_update(stats: &Value) -> Option<Value> {
    let size = stats["context_length"].as_u64().filter(|n| *n > 0)?;
    Some(
        json!({"sessionUpdate":"usage_update","size":size,"used":stats["context_tokens"].as_u64().unwrap_or_default()}),
    )
}
pub fn turn_usage(stats: &Value) -> Option<Value> {
    if !stats.is_object() {
        return None;
    }
    let mut out = json!({});
    for (src, key) in [
        ("input_tokens", "inputTokens"),
        ("output_tokens", "outputTokens"),
        ("total_tokens", "totalTokens"),
        ("reasoning_tokens", "thoughtTokens"),
        ("cache_read_tokens", "cachedReadTokens"),
    ] {
        let count = stats[src].as_u64().unwrap_or_default();
        if count > 0 || !matches!(key, "thoughtTokens" | "cachedReadTokens") {
            out[key] = count.into();
        }
    }
    Some(out)
}
pub fn title_update(title: &str, utc: &str) -> Value {
    json!({"sessionUpdate":"session_info_update","title":title,"updatedAt":utc})
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        api_mode,
        base_url,
        edit_approval_policy,
        provider,
        reasoning_effort,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Stats {
        context_length,
    }
}

crate::native::inputs::required! {
    Speed {
        value,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Speed {
        options || [],
    }
    Stats {
        cache_read_tokens || null,
        context_tokens || 0,
        input_tokens || 0,
        output_tokens || 0,
        reasoning_tokens || null,
        total_tokens || 0,
    }
}

crate::native::inputs::normalized! {
    Info {
        model_strip ["model"] trim true true => "",
    }
}
