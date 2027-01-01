//! Expand only a new assistant turn. No tool dispatch or registry access.
use super::{
    anthropic_message_convert::sanitize_tool_id,
    message_sanitization::{
        deterministic_call_id, escape_invalid_chars_in_json_strings, uniquify_tool_call_ids,
    },
};
use crate::session_rules::{
    tool_call_entries::{normalize_tool_call_entries, Entry},
    turns::coalesce_tool_call_id,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
pub const MAX_CALLS_PER_DISPATCH: usize = 10;
const SIDECARS: [(&str, bool); 2] = [
    ("anthropic_content_blocks", true),
    ("bedrock_content_blocks", false),
];

fn decode(v: &Value) -> Option<Value> {
    match v.as_str() {
        Some(s) => serde_json::from_str(&escape_invalid_chars_in_json_strings(s)).ok(),
        None => Some(v.clone()),
    }
}
fn batch(call: &Value) -> Option<Vec<Entry>> {
    if call["function"]["name"] != "tool_call" {
        return None;
    }
    let mut args = decode(&call["function"]["arguments"])?;
    if !args.is_object() {
        return None;
    }
    if args["calls"].is_string() {
        args["calls"] = decode(&args["calls"])?;
    }
    if let Some(rows) = args.get_mut("calls").and_then(Value::as_array_mut) {
        if !(2..=MAX_CALLS_PER_DISPATCH).contains(&rows.len()) {
            return None;
        }
        for row in rows {
            if row["arguments"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
            {
                row["arguments"] = decode(&row["arguments"])?;
            }
        }
    }
    let entries = normalize_tool_call_entries(&args).ok()?;
    if !(2..=MAX_CALLS_PER_DISPATCH).contains(&entries.len())
        || entries.iter().all(|e| e.name.starts_with("connectors__"))
    {
        return None;
    }
    Some(entries)
}
// Match the upstream single-entry envelope and JSON separators for stable replay.
fn spaced(value: &Value) -> String {
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(spaced).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(obj) => format!(
            "{{{}}}",
            obj.iter()
                .map(|(k, v)| format!("{}: {}", Value::String(k.clone()), spaced(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => value.to_string(),
    }
}
pub fn expand_local_tool_batches(
    calls: &[Value],
    mut provider_data: Option<&mut Value>,
) -> Vec<Value> {
    let mut expanded = Vec::new();
    let mut replacements = HashMap::new();
    for parent in calls {
        let Some(entries) = batch(parent) else {
            expanded.push(parent.clone());
            continue;
        };
        let parent_id = coalesce_tool_call_id(parent);
        let first = expanded.len();
        for (index, entry) in entries.into_iter().enumerate() {
            let arguments = format!(
                "{{\"calls\": [{{\"name\": {}, \"arguments\": {}}}]}}",
                Value::String(entry.name),
                spaced(&entry.arguments)
            );
            let mut child = if index == 0 {
                parent.clone()
            } else {
                let id =
                    deterministic_call_id("tool_call", &format!("{parent_id}{arguments}"), index);
                let mut row = json!({"id":id,"type":"function","function":{"name":"tool_call"}});
                let position = &parent["_codex_output_index"];
                if position.is_i64() || position.is_u64() {
                    row["_codex_output_index"] = position.clone();
                }
                row
            };
            child["function"]["arguments"] = arguments.into();
            expanded.push(child);
        }
        replacements.insert(parent_id.to_owned(), expanded[first..].to_vec());
    }
    let original = ids(&expanded);
    if let Some(data) = provider_data
        .as_deref_mut()
        .filter(|_| !replacements.is_empty())
    {
        replace_native_tool_blocks(data, &replacements);
    }
    uniquify_tool_call_ids(&mut expanded, &[]);
    if let Some(data) = provider_data.filter(|_| !replacements.is_empty()) {
        sync_native_tool_ids(data, &original, &expanded);
    }
    expanded
}
fn ids(calls: &[Value]) -> Vec<String> {
    calls
        .iter()
        .map(|v| coalesce_tool_call_id(v).to_owned())
        .collect()
}
fn tool_id(block: &Value, anthropic: bool) -> Option<&str> {
    if anthropic {
        if block["type"] != "tool_use" {
            return None;
        }
        block["id"].as_str()
    } else {
        block["toolUse"]["toolUseId"].as_str()
    }
}
fn update_id(block: &mut Value, anthropic: bool, id: &str) {
    if anthropic {
        block["id"] = id.into();
    } else {
        block["toolUse"]["toolUseId"] = id.into();
    }
}
pub fn sync_native_tool_ids(data: &mut Value, original: &[String], calls: &[Value]) {
    let repaired = ids(calls);
    if repaired.as_slice() == original || original.len() != repaired.len() {
        return;
    }
    let sanitized = original
        .iter()
        .map(|s| sanitize_tool_id(s))
        .collect::<Vec<_>>();
    for (key, anthropic) in SIDECARS {
        let Some(blocks) = data.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        let seen = blocks
            .iter()
            .filter_map(|b| tool_id(b, anthropic))
            .collect::<Vec<_>>();
        if !seen.iter().copied().eq(original.iter().map(String::as_str))
            && !seen
                .iter()
                .copied()
                .eq(sanitized.iter().map(String::as_str))
        {
            continue;
        }
        for (block, id) in blocks
            .iter_mut()
            .filter(|b| tool_id(b, anthropic).is_some())
            .zip(&repaired)
        {
            update_id(block, anthropic, id);
        }
    }
}
pub fn replace_native_tool_blocks(data: &mut Value, replacements: &HashMap<String, Vec<Value>>) {
    for (key, anthropic) in SIDECARS {
        let Some(blocks) = data.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        let mut out = Vec::new();
        for block in std::mem::take(blocks) {
            let Some(children) = tool_id(&block, anthropic).and_then(|id| replacements.get(id))
            else {
                out.push(block);
                continue;
            };
            let replacement = children
                .iter()
                .map(|child| {
                    let mut row = block.clone();
                    update_id(&mut row, anthropic, coalesce_tool_call_id(child));
                    let tool = if anthropic {
                        &mut row
                    } else {
                        &mut row["toolUse"]
                    };
                    tool["name"] = child["function"]["name"].clone();
                    tool["input"] = decode(&child["function"]["arguments"])?;
                    Some(row)
                })
                .collect::<Option<Vec<_>>>();
            if let Some(items) = replacement {
                out.extend(items);
            } else {
                out.push(block);
            }
        }
        *blocks = out;
    }
}
pub fn prune_native_tool_blocks(data: &mut Value, emitted: &[Value], kept: &[Value]) {
    let keep = kept
        .iter()
        .map(coalesce_tool_call_id)
        .collect::<HashSet<_>>();
    let dropped = emitted
        .iter()
        .map(coalesce_tool_call_id)
        .filter(|id| !id.is_empty() && !keep.contains(id))
        .collect::<HashSet<_>>();
    for (key, anthropic) in SIDECARS {
        if let Some(blocks) = data.get_mut(key).and_then(Value::as_array_mut) {
            blocks.retain(|b| tool_id(b, anthropic).is_none_or(|id| !dropped.contains(id)));
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        id,
        tool_use ["toolUse"],
        type_field ["type"],
    }
    Tool {
        tool_use_id ["toolUseId"],
    }
}

crate::native::inputs::required! {
    Block {
        tool_use ["toolUse"],
    }
    Entry {
        name,
    }
}
