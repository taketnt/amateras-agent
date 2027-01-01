//! Dedupe an original prompt and the surviving user content in a rotation handoff.
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MERGED: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
const PRIOR: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const END: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
fn summary(s: &str) -> bool {
    s.starts_with("[CONTEXT COMPACTION — REFERENCE ONLY]") || s.starts_with("[CONTEXT SUMMARY]:")
}
pub fn canonical_replayed_user_content(m: &Value) -> (Value, bool) {
    if m["role"] != "user" {
        return (Value::Null, false);
    }
    let content = &m["content"];
    let text = content.as_str().unwrap_or_default().trim();
    if let Some(words) = crate::session_rules::turns::sidecar_steer_text(m) {
        return (json!(words), false);
    }
    if m["display_kind"]
        .as_str()
        .is_some_and(|s| !s.is_empty() && s != "hidden")
    {
        return (content.clone(), false);
    }
    if let Some((prior, after)) = text.split_once(MERGED) {
        let prior = prior.trim().trim_start_matches(PRIOR).trim();
        if !prior.is_empty() && (summary(after.trim_start()) || m["_compressed_summary"] == true) {
            return (json!(prior), true);
        }
    }
    if summary(text) || m["_compressed_summary"] == true {
        if let Some((_, live)) = text.split_once(END) {
            if !live.trim().is_empty() {
                return (json!(live.trim_start()), true);
            }
        }
    }
    if let Some(blocks) = content.as_array() {
        let mut live = blocks.clone();
        live.retain(|v| !v["text"].as_str().is_some_and(|s| summary(s.trim_start())));
        if !live.is_empty() && live.len() != blocks.len() {
            return (Value::Array(live), true);
        }
    }
    (content.clone(), false)
}
fn empty(v: &Value) -> bool {
    v.is_null() || v == "" || v.as_array().is_some_and(Vec::is_empty)
}
fn barrier(m: &Value) -> bool {
    m["role"] == "assistant" && (!empty(&m["content"]) || !empty(&m["tool_calls"]))
}
pub fn exact_replayed_user_clone_key(
    timestamp: &Value,
    content: &Value,
) -> Option<(String, String)> {
    if timestamp.is_null() || empty(content) {
        return None;
    }
    let ts = timestamp
        .as_f64()
        .map_or_else(|| timestamp.to_string(), |n| n.to_string());
    Some((ts, content.to_string()))
}
pub fn find_duplicate_replayed_user_message(
    messages: &[Value],
    m: &Value,
) -> Option<(usize, bool)> {
    let (content, prefer_current) = canonical_replayed_user_content(m);
    if empty(&content) {
        return None;
    }
    for (i, prev) in messages.iter().enumerate().rev() {
        if barrier(prev) {
            break;
        }
        if prev["role"] == "user" {
            let (old, composite) = canonical_replayed_user_content(prev);
            if old == content && (prefer_current || composite || content.is_string()) {
                return Some((i, prefer_current));
            }
        }
    }
    None
}

#[derive(Default)]
pub struct ReplayUserIndex {
    exact: HashMap<(String, String), Value>,
    recent: HashSet<String>,
}
impl ReplayUserIndex {
    /// Call before appending each row. A later exact clone replaces the older row.
    pub fn skip(&mut self, messages: &mut Vec<Value>, m: &Value) -> bool {
        if m["role"] != "user" {
            if barrier(m) {
                self.recent.clear();
            }
            return false;
        }
        let (content, _) = canonical_replayed_user_content(m);
        let key = exact_replayed_user_clone_key(&m["timestamp"], &content);
        let index = key
            .as_ref()
            .and_then(|k| self.exact.get(k))
            .and_then(|prev| messages.iter().position(|v| v == prev));
        if let Some(i) = index {
            messages.remove(i);
        } else if content.as_str().is_none_or(|s| self.recent.contains(s)) {
            if let Some((i, replace)) = find_duplicate_replayed_user_message(messages, m) {
                if !replace {
                    return true;
                }
                messages.remove(i);
            }
        }
        if let Value::String(s) = content {
            self.recent.insert(s);
        }
        if let Some(k) = key {
            self.exact.insert(k, m.clone());
        }
        false
    }
}

crate::native::inputs::fields! {
    Msg {
        content,
        role,
        timestamp,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    LiveView {
        content,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        content_or_tool_calls ["content", "tool_calls"],
    }
    Prev {
        content_or_tool_calls ["content", "tool_calls"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prev {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::checks! {
    Msg {
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_user ["role"] ne => "user",
    }
    Prev {
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_user ["role"] eq => "user",
    }
}
