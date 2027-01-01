use crate::session_rules::turns::{
    coalesce_tool_call_id, valid_uid_map_value, TOOL_CALL_UID, TOOL_CALL_UIDS,
};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

pub const ABSORBED_MESSAGE_UIDS: &str = "_absorbed_message_uids";
pub const MESSAGE_UID: &str = "message_uid";

fn live_or_column<'a>(m: &'a Value, key: &str, column: &str) -> &'a Value {
    m.get(key).unwrap_or(&m[column])
}
fn decoded(v: &Value) -> Value {
    match v.as_str() {
        Some(s) => serde_json::from_str(s).unwrap_or_default(),
        None => v.clone(),
    }
}
pub fn uid_list(v: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let items = decoded(v);
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .map(str::to_owned)
        .collect()
}
pub fn uid_map(v: &Value) -> Map<String, Value> {
    let mut map = decoded(v).as_object().cloned().unwrap_or_default();
    map.retain(|k, v| !k.is_empty() && valid_uid_map_value(v));
    map
}
pub fn tool_call_uid_map(m: &Value) -> Map<String, Value> {
    uid_map(live_or_column(m, TOOL_CALL_UIDS, "tool_call_uids"))
}
pub fn absorbed_uids_json(m: &Value) -> Option<String> {
    let ids = uid_list(live_or_column(
        m,
        ABSORBED_MESSAGE_UIDS,
        "absorbed_message_uids",
    ));
    (!ids.is_empty()).then(|| json!(ids).to_string())
}
pub fn tool_call_uids_json(m: &Value) -> Option<String> {
    let ids = tool_call_uid_map(m);
    (!ids.is_empty()).then(|| Value::Object(ids).to_string())
}
pub fn tool_call_uid_or_none(m: &Value) -> Option<&str> {
    live_or_column(m, TOOL_CALL_UID, "tool_call_uid")
        .as_str()
        .filter(|s| !s.is_empty())
}
fn live_extends(live: &Value, stored: &Value) -> bool {
    let Some(ids) = live.as_array() else {
        return false;
    };
    let prefix = stored
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(stored));
    ids.starts_with(prefix)
}
pub fn fill_missing_tool_call_uids(row: &Value, m: &mut Value) {
    let Some(calls) = m["tool_calls"].as_array() else {
        return;
    };
    let named: HashSet<_> = calls.iter().map(coalesce_tool_call_id).collect();
    let mut live = m[TOOL_CALL_UIDS].as_object().cloned().unwrap_or_default();
    let mut changed = false;
    for (key, v) in uid_map(&row["tool_call_uids"]) {
        if named.contains(key.as_str()) && !live.contains_key(&key) {
            live.insert(key, v);
            changed = true;
        }
    }
    if changed {
        m[TOOL_CALL_UIDS] = Value::Object(live);
    }
}
pub fn restore_row_identity(row: &Value, m: &mut Value) {
    if !m.is_object() {
        return;
    }
    if row[MESSAGE_UID].as_str().is_some_and(|s| !s.is_empty()) {
        m[MESSAGE_UID] = row[MESSAGE_UID].clone();
    }
    let stored = uid_map(&row["tool_call_uids"]);
    if !stored.is_empty() {
        let mut live = m[TOOL_CALL_UIDS].as_object().cloned().unwrap_or_default();
        for (key, v) in stored {
            if !live.get(&key).is_some_and(|old| live_extends(old, &v)) {
                live.insert(key, v);
            }
        }
        m[TOOL_CALL_UIDS] = Value::Object(live);
    }
    if let Some(uid) = tool_call_uid_or_none(row) {
        m[TOOL_CALL_UID] = json!(uid);
    }
}
pub fn restore_identity_columns(row: &Value, m: &mut Value) {
    restore_row_identity(row, m);
    let ids = uid_list(&row["absorbed_message_uids"]);
    if m.is_object() && !ids.is_empty() {
        m[ABSORBED_MESSAGE_UIDS] = json!(ids);
    }
}
pub fn stable_tool_key(row: &Value) -> Option<Value> {
    if row["role"] != "assistant" {
        return None;
    }
    let calls = decoded(&row["tool_calls"]);
    let ids: Vec<_> = calls
        .as_array()?
        .iter()
        .map(coalesce_tool_call_id)
        .collect();
    if ids.is_empty() || ids.iter().any(|id| id.is_empty()) {
        return None;
    }
    Some(json!([
        "assistant",
        null,
        row["timestamp"],
        row["tool_call_id"],
        ids,
        row["tool_name"]
    ]))
}

crate::native::inputs::fields! {
    Msg {
        tool_calls,
    }
}

crate::native::inputs::required! {
    Row {
        absorbed_message_uids,
        role,
        timestamp,
        tool_call_id,
        tool_call_uid,
        tool_call_uids,
        tool_calls,
        tool_name,
    }
}
