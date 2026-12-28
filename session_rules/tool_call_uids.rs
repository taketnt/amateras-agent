//! Occurrence identifiers are minted only on explicit construction, never while reading history.
use super::turns::{coalesce_tool_call_id, valid_uid_map_value};
use serde_json::{Map, Value};

/// The caller supplies the UID generator so that the storage layer owns identity allocation.
pub fn tool_call_uid_map(
    value: &Value,
    calls: &[Value],
    mut mint: impl FnMut() -> String,
) -> Map<String, Value> {
    let mut map = Map::new();
    if let Some(existing) = value.as_object() {
        for (key, item) in existing {
            if key.is_empty() || !valid_uid_map_value(item) {
                continue;
            }
            let mut entry = item.clone();
            if let Some(slots) = entry.as_array_mut() {
                for slot in slots.iter_mut().filter(|slot| slot.is_null()) {
                    *slot = Value::String(mint());
                }
            }
            map.insert(key.clone(), entry);
        }
    }
    for call in calls {
        let id = coalesce_tool_call_id(call);
        if !id.is_empty() {
            map.entry(id).or_insert_with(|| Value::String(mint()));
        }
    }
    map
}
