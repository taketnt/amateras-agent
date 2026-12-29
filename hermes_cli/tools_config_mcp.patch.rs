use serde_json::{json, Value};

pub(super) fn change_filter(filter: &mut Value, tool: &str, enable: bool) {
    if let Some(included) = filter.get_mut("include").and_then(Value::as_array_mut) {
        if !enable {
            included.retain(|v| v != tool);
        } else if !included.iter().any(|v| v == tool) {
            included.push(json!(tool));
        }
    } else {
        super::change_filter_original(filter, tool, enable);
    }
}
