use serde_json::{json, Value};
pub fn sanitize_session_id(id: &str) -> String {
    if id.is_empty() || matches!(id, "." | "..") {
        return "unknown-session".into();
    }
    id.chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}
pub fn slot_metrics(label: &str, usage: &Value, output: Option<&str>) -> Value {
    let mut result = json!({"label":label});
    for field in [
        "model",
        "provider",
        "temperature",
        "input_tokens",
        "output_tokens",
        "total_tokens",
        "reasoning_tokens",
        "cost_usd",
        "cost_status",
        "cost_source",
    ] {
        if let Some(value) = usage.get(field).filter(|v| !v.is_array() && !v.is_object()) {
            result[field] = value.clone()
        }
    }
    if let Some(text) = output {
        result["output"] = text.into()
    }
    result
}

crate::hermes_cli::config::readers! {
    MoaCfg {
        save_traces,
        trace_dir,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    MoaCfg {
        save_traces,
        trace_dir,
    }
}

crate::native::inputs::edits! {
    Trace {
        pop_input_messages remove ["input_messages"] => null,
    }
}

crate::native::inputs::assign! {
    Trace {
        set_output ["output"],
    }
}

crate::native::inputs::checks! {
    MoaCfg {
        has_save_traces ["save_traces"] truthy,
    }
}
