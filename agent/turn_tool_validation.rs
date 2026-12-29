use super::{
    message_sanitization::{
        deterministic_call_id, normalize_provider_tool_call_ids, uniquify_tool_call_ids,
    },
    tool_call_batches::sync_native_tool_ids,
};
use crate::session_rules::turns::coalesce_tool_call_id;
use serde_json::Value;
pub fn normalize_tool_args(raw: &Value) -> String {
    match raw {
        Value::Null => "{}".into(),
        Value::String(s) if s.trim().is_empty() => "{}".into(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}
/// Only fresh responses are repaired. Persisted call identities stay immutable.
pub fn repair_turn_tool_ids(
    msg: &mut Value,
    history: &[Value],
    held: &[String],
) -> Result<(), String> {
    let Some(calls) = msg.get_mut("tool_calls").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    if calls.len() > 32 {
        return Err("invalid or excessive tool calls".into());
    }
    let original: Vec<_> = calls
        .iter()
        .map(|c| coalesce_tool_call_id(c).to_owned())
        .collect();
    let mut seen = std::collections::HashSet::new();
    for id in &original {
        if !id.is_empty() && !seen.insert(id) {
            return Err("duplicate tool call ID in batch".into());
        }
    }
    let mut taken = held.to_vec();
    taken.extend(
        history
            .iter()
            .filter(|m| m["role"] == "assistant")
            .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
            .map(|c| coalesce_tool_call_id(c).to_owned()),
    );
    for (index, c) in calls.iter_mut().enumerate() {
        if !c.is_object() {
            return Err("invalid tool call batch".into());
        }
        if coalesce_tool_call_id(c).is_empty() {
            let f = &c["function"];
            let id = deterministic_call_id(
                f["name"].as_str().unwrap_or_default(),
                &normalize_tool_args(&f["arguments"]),
                index,
            );
            c["id"] = id.into();
        }
    }
    uniquify_tool_call_ids(calls, &taken);
    normalize_provider_tool_call_ids(calls);
    uniquify_tool_call_ids(calls, &taken);
    if original
        .iter()
        .zip(calls.iter())
        .any(|(old, c)| old != coalesce_tool_call_id(c))
    {
        let repaired = calls.clone();
        if let Some(data) = msg.get_mut("provider_data").filter(|d| d.is_object()) {
            sync_native_tool_ids(data, &original, &repaired)
        }
    }
    Ok(())
}
pub fn validate_tool_calls(calls: &[Value]) -> Result<(), String> {
    if calls.len() > 32 {
        return Err("invalid or excessive tool calls".into());
    }
    let mut ids = std::collections::HashSet::new();
    for c in calls {
        let id = coalesce_tool_call_id(c);
        if id.is_empty()
            || !ids.insert(id)
            || c["type"] != "function"
            || c["function"]["name"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err("invalid tool call batch".into());
        }
    }
    Ok(())
}
