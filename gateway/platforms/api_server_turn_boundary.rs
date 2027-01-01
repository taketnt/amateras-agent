use crate::session_rules::results::result_turn_start;
use serde_json::{json, Value};
pub fn same_transcript_prefix(messages: &[Value], prefix: &[Value]) -> bool {
    messages.len() >= prefix.len()
        && messages.iter().zip(prefix).all(|(a, b)| {
            if !a.is_object() || !b.is_object() {
                return a == b;
            }
            ["role", "content", "tool_calls", "tool_call_id"]
                .iter()
                .all(|k| a[*k] == b[*k])
        })
}
pub fn response_turn_start_index(history: &[Value], user: &Value, result: &Value) -> usize {
    let Some(messages) = result["messages"].as_array().filter(|a| !a.is_empty()) else {
        return 0;
    };
    if result["_messages_are_turn_suffix"] == true {
        return 0;
    }
    let (start, index) = result_turn_start(result, user);
    if index.is_some()
        || result["current_turn_message_uid"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        return start;
    }
    if !same_transcript_prefix(messages, history) {
        return 0;
    }
    let next = json!({"role":"user","content":user});
    history.len() + usize::from(same_transcript_prefix(&messages[history.len()..], &[next]))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        current_turn_message_uid,
        messages,
        messages_are_turn_suffix ["_messages_are_turn_suffix"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_messages_are_turn_suffix ["_messages_are_turn_suffix"] truthy,
    }
}
