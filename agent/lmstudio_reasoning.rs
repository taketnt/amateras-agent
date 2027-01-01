use serde_json::Value;
fn word(raw: &str) -> &str {
    match raw {
        "off" => "none",
        "on" => "medium",
        s => s,
    }
}
pub fn resolve_lmstudio_effort(config: &Value, allowed: &[Value]) -> Option<String> {
    let raw = config["effort"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let selected = if config["enabled"] == false {
        "none"
    } else {
        match word(&raw) {
            "max" | "ultra" | "persistent" => "xhigh",
            s @ ("none" | "minimal" | "low" | "medium" | "high" | "xhigh") => s,
            _ => "medium",
        }
    };
    (allowed.is_empty()
        || allowed
            .iter()
            .filter_map(Value::as_str)
            .any(|s| word(s) == selected))
    .then(|| selected.into())
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        enabled,
        effort,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ReasoningConfig {
        effort || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ReasoningConfig {
        enabled,
    }
}

crate::native::inputs::checks! {
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
}

crate::native::inputs::normalized! {
    ReasoningConfig {
        effort_strip_lower ["effort"] trim_lower false true => "",
    }
}
