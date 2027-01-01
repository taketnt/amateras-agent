//! Choose wire-only repairs after route selection. Never mutate stored conversation rows.
use serde_json::Value;
pub fn project(request: &mut Value, options: &Value) {
    let model = if options["provider"] == "moa" {
        options["last_aggregator_slot"]["model"].as_str()
    } else {
        None
    }
    .or_else(|| request["model"].as_str())
    .unwrap_or_default();
    if super::moonshot_schema::is_moonshot_model(model) {
        if let Some(tools) = request.get_mut("tools").and_then(Value::as_array_mut) {
            super::moonshot_schema::sanitize_moonshot_tools(tools)
        }
    }
    if request.get("reasoning_effort").is_none() {
        if let Some(effort) = super::reasoning_params::effort(options) {
            request["reasoning_effort"] = Value::String(effort)
        }
    }
}

crate::native::inputs::fields! {
    Message {
        tool_calls,
    }
}

crate::native::inputs::checks! {
    Message {
        has_tool_calls ["tool_calls"] truthy,
    }
}
