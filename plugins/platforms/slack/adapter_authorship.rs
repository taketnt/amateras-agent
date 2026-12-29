//! A forwarded copy may have been deduplicated into the event's own file list.
use super::adapter_forwarded::{file_id, files_with_forwarded, objects};
use serde_json::Value;
use std::collections::HashSet;

pub fn not_senders_file(event: &Value) -> impl Fn(usize, &Value) -> bool + '_ {
    let own = objects(&event["files"]).count();
    let sender = event["user"].as_str();
    let forwarded: HashSet<String> = files_with_forwarded(&Value::Null, &event["attachments"])
        .into_iter()
        .filter_map(file_id)
        .map(str::to_owned)
        .collect();
    move |index, file| {
        index >= own
            || file_id(file).is_some_and(|id| forwarded.contains(id))
            || match file.get("user") {
                None | Some(Value::Null) => false,
                Some(Value::String(user)) => !user.is_empty() && Some(user.as_str()) != sender,
                _ => true,
            }
    }
}

pub fn attachment_label(file: &Value) -> String {
    file["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| file_id(file))
        .unwrap_or("this attachment")
        .replace('@', "_")
}
