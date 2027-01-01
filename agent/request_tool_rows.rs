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

/// Map result aliases before projection removes provider-specific call IDs.
/// Restrict matching to the immediately preceding batch of parallel calls.
pub fn align_result_ids(rows: &mut [Value]) {
    use crate::session_rules::turns::{
        coalesce_tool_call_id, tool_call_id_variants, tool_result_id_variants,
    };
    use std::collections::HashMap;
    let mut aliases: HashMap<String, Option<String>> = HashMap::new();
    for row in rows {
        if row["role"] == "tool" {
            let mut candidates = tool_result_id_variants(&row["tool_call_id"])
                .into_iter()
                .filter_map(|key| aliases.get(key));
            if let Some(Some(id)) = candidates.next() {
                if candidates.all(|other| other.as_ref() == Some(id)) {
                    row["tool_call_id"] = Value::String(id.clone());
                }
            }
            continue;
        }
        aliases.clear();
        if row["role"] != "assistant" {
            continue;
        }
        for call in row
            .get_mut("tool_calls")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let id = call["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| coalesce_tool_call_id(call))
                .to_owned();
            if id.is_empty() {
                continue;
            }
            for key in tool_call_id_variants(call) {
                let entry = aliases
                    .entry(key.to_owned())
                    .or_insert_with(|| Some(id.clone()));
                if entry.as_ref() != Some(&id) {
                    *entry = None;
                }
            }
            call["id"] = Value::String(id);
        }
    }
}

crate::native::inputs::fields! {
    Message {
        tool_calls,
    }
}

crate::native::inputs::assign! {
    Message {
        set_tool_calls ["tool_calls"],
    }
}
