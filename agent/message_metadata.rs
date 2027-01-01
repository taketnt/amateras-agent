use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const DATA_USE: &str = "data_use";

pub fn data_use_requirement<'a>(messages: impl IntoIterator<Item = &'a Value>) -> BTreeSet<String> {
    messages
        .into_iter()
        .flat_map(|m| m[DATA_USE].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
pub fn stamp_data_use(message: &mut Value, requires: &[String]) {
    if requires.is_empty() || !message.is_object() {
        return;
    }
    message[DATA_USE] = json!(requires);
    if !message["display_metadata"].is_object() {
        message["display_metadata"] = json!({});
    }
    message["display_metadata"][DATA_USE] = json!(requires);
}
pub fn lift_data_use(message: &mut Value) {
    let requirements = &message["display_metadata"][DATA_USE];
    if requirements.as_array().is_some_and(|a| !a.is_empty()) {
        message[DATA_USE] = requirements.clone();
    }
}
pub fn without_data_use(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .cloned()
        .map(|mut row| {
            if let Some(obj) = row.as_object_mut() {
                obj.remove(DATA_USE);
            }
            row
        })
        .collect()
}

pub const REQUEST_REASONING_TOKENS: &str = "_replayed_reasoning_tokens";
pub const REPLAYED_REASONING_TOKENS: &str = "reasoning_tokens";

/// Shared by wire cleanup and size estimation. A caller's local metadata
/// must never contribute to the prompt budget or be forwarded downstream.
pub fn persistence_only(key: &str) -> bool {
    matches!(
        key,
        "timestamp"
            | "display_kind"
            | "display_metadata"
            | "_row_id"
            | "_submit_row_session_id"
            | "_turn_token"
            | "message_uid"
            | "_absorbed_message_uids"
            | "_tool_call_uid"
            | "_tool_call_uids"
            | "_merged_durable_rows"
            | "_unnamed_durable_rows"
            | "_retired_durable_rows"
            | "_db_row_snapshot"
            | "_canonical_row"
            | "_restored_from_store"
            | "_tool_write_retry"
            | "_db_persisted"
            | "_merged_turn_prefix"
            | "_merged_turn_spans"
    )
}
pub fn stamp_reasoning_tokens(message: &mut Value, tokens: i64) {
    if !message.is_object() {
        return;
    }
    if tokens > 0 {
        if !message["display_metadata"].is_object() {
            message["display_metadata"] = json!({});
        }
        message["display_metadata"][REPLAYED_REASONING_TOKENS] = json!(tokens);
    } else if let Some(meta) = message
        .get_mut("display_metadata")
        .and_then(Value::as_object_mut)
    {
        meta.remove(REPLAYED_REASONING_TOKENS);
    }
}
pub fn stamped_reasoning_tokens(message: &Value) -> usize {
    let count = message
        .get(REQUEST_REASONING_TOKENS)
        .filter(|n| !n.is_null())
        .unwrap_or(&message["display_metadata"][REPLAYED_REASONING_TOKENS]);
    count
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .unwrap_or_default()
}
pub fn drop_request_reasoning_tokens(rows: &mut [Value]) {
    for map in rows.iter_mut().filter_map(Value::as_object_mut) {
        map.remove(REQUEST_REASONING_TOKENS);
    }
}

pub(crate) fn prepare_accounting_copy(row: &mut Value) {
    let tokens = stamped_reasoning_tokens(row);
    if let Some(o) = row.as_object_mut() {
        o.retain(|k, _| !persistence_only(k) && k != REQUEST_REASONING_TOKENS);
        if tokens > 0 && o.get("role").is_some_and(|r| r == "assistant") {
            o.insert(REQUEST_REASONING_TOKENS.into(), json!(tokens));
        }
    }
}

crate::native::inputs::fields! {
    Message {
        display_metadata,
        timestamp,
    }
    Msg {
        compressed_summary ["_compressed_summary"],
        display_metadata,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        display_metadata => {},
    }
    ToolRow {
        name,
        tool_name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ToolRow {
        tool_name_or_name ["tool_name", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prior {
        role,
    }
    Second {
        delegated_brief ["_delegated_brief"],
    }
}

crate::native::inputs::assign! {
    Fields {
        set_display_metadata ["display_metadata"],
    }
    Merged {
        set_delegated_brief ["_delegated_brief"] => true,
    }
    Message {
        set_display_metadata ["display_metadata"],
        set_timestamp ["timestamp"],
    }
}

crate::native::inputs::checks! {
    Message {
        timestamp_is_null ["timestamp"] eq => null,
    }
    Prior {
        role_is_not_assistant ["role"] ne => "assistant",
        role_is_user ["role"] eq => "user",
    }
    Second {
        has_delegated_brief ["_delegated_brief"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_copy_does_not_change_replay_requirements() {
        let mut msg = json!({"display_metadata":{"key":1}});
        stamp_data_use(&mut msg, &["local".into()]);
        let mut wire = without_data_use(std::slice::from_ref(&msg));
        assert!(wire[0].get(DATA_USE).is_none());
        lift_data_use(&mut wire[0]);
        assert_eq!(msg, wire[0]);
    }
}
