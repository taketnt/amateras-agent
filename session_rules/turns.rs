use serde_json::Value;

pub const TOOL_CALL_UID: &str = "_tool_call_uid";
pub const TOOL_CALL_UIDS: &str = "_tool_call_uids";

/// Responses uses call_id, while Chat Completions uses id.
pub fn coalesce_tool_call_id(call: &Value) -> &str {
    for field in ["call_id", "id"] {
        if let Some(raw) = call[field]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some((left, _)) = raw.split_once('|') {
                if !left.trim().is_empty() {
                    return left.trim();
                }
            }
            return raw;
        }
    }
    ""
}

use std::collections::{HashMap, HashSet};

fn variants<'a>(fields: impl IntoIterator<Item = &'a Value>) -> HashSet<&'a str> {
    let mut ids = HashSet::new();
    for raw in fields
        .into_iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ids.insert(raw);
        ids.extend(raw.split('|').map(str::trim).filter(|s| !s.is_empty()));
    }
    ids
}

pub fn tool_call_id_variants(call: &Value) -> HashSet<&str> {
    variants([&call["id"], &call["call_id"], &call["response_item_id"]])
}
pub fn tool_result_id_variants(id: &Value) -> HashSet<&str> {
    variants([id])
}

/// Folded assistant rows can have an array of UIDs for one repeated provider id.
/// A null slot still consumes its position.
pub fn ordered_tool_call_uids<'a>(calls: &[Value], uids: &'a Value) -> Vec<Option<&'a str>> {
    let mut seen = HashMap::new();
    calls
        .iter()
        .map(|call| {
            let id = coalesce_tool_call_id(call);
            let value = uids.get(id)?;
            let raw = if let Some(slots) = value.as_array() {
                let next = seen.entry(id).or_insert(0);
                let n = *next;
                *next += 1;
                slots.get(n)?
            } else {
                value
            };
            raw.as_str().filter(|s| !s.is_empty())
        })
        .collect()
}

pub fn valid_uid_map_value(v: &Value) -> bool {
    let valid = |item: &Value| item.as_str().is_some_and(|s| !s.is_empty());
    valid(v)
        || v.as_array().is_some_and(|slots| {
            slots.iter().any(valid) && slots.iter().all(|item| item.is_null() || valid(item))
        })
}
