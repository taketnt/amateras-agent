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
