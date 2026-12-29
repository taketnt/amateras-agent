use serde_json::Value;

pub fn drop_results_without_ids(messages: &mut Vec<Value>) {
    messages.retain(|m| {
        m["role"] != "tool"
            || m["tool_call_id"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty())
    });
}

pub fn tool_call_projection(options: &Value) -> impl Fn(&mut Value) {
    let model = options["model"].as_str().unwrap_or_default().to_lowercase();
    let keep = model.contains("gemini")
        || model.contains("gemma")
        || matches!(options["provider"].as_str(), Some("gemini" | "vertex"))
        || options["profile"]["replays_tool_call_signatures"] == true
        || super::request_compat::gemini_endpoint(options["base_url"].as_str().unwrap_or_default());
    let strip = options["sanitize_tool_calls"] == true;
    move |message| {
        if !strip {
            return;
        }
        if let Some(calls) = message.get_mut("tool_calls").and_then(Value::as_array_mut) {
            for obj in calls.iter_mut().filter_map(Value::as_object_mut) {
                for key in ["call_id", "response_item_id", "_codex_output_index"] {
                    obj.remove(key);
                }
                if !keep {
                    obj.remove("extra_content");
                }
            }
        }
    }
}
