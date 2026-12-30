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
    let keep = super::reasoning_carriers::gemini_route(options)
        || options["profile"]["replays_tool_call_signatures"] == true;
    let strip = options["sanitize_tool_calls"] == true
        || super::chat_completion_helpers::has_route(options);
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
