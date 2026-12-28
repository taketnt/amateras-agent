use super::tool_call_entries::{canonical_name, decode, normalize_tool_call_entries};
use serde_json::Value;

pub fn tool_run_end(messages: &[Value], start: usize) -> usize {
    let mut end = start;
    while messages.get(end).is_some_and(|m| m["role"] == "tool") {
        end += 1
    }
    end
}

pub(super) fn call_names(call: &Value) -> Vec<String> {
    let f = &call["function"];
    let Some(name) = f["name"].as_str().filter(|s| !s.is_empty()) else {
        return vec![];
    };
    let mut names = vec![canonical_name(name).to_owned()];
    if name == "tool_call" {
        if let Ok(entries) = decode(&f["arguments"]).and_then(|a| normalize_tool_call_entries(&a)) {
            names.extend(entries.iter().map(|e| canonical_name(&e.name).to_owned()));
        }
    }
    names
}
