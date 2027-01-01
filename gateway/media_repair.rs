//! Repair explicitly marked screenshots using this turn's computer-use results only.
use crate::session_rules::tool_call_entries::normalize_tool_call_entries;
use serde_json::Value;
use std::collections::HashMap;
fn nonempty(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
fn underlying(name: &str, args: &Value) -> String {
    if name != "tool_call" {
        return name.into();
    }
    let parsed = args
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let arg = parsed.as_ref().unwrap_or(args);
    if arg.is_object() {
        if let Ok(entries) = normalize_tool_call_entries(arg) {
            if let [entry] = entries.as_slice() {
                return entry.name.clone();
            }
        }
    }
    name.into()
}
pub fn tool_name_by_call_id(messages: &[Value]) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for message in messages.iter().filter(|v| v["role"] == "assistant") {
        for call in message["tool_calls"].as_array().into_iter().flatten() {
            let function = &call["function"];
            let Some(id) = nonempty(&call["id"]).or_else(|| nonempty(&call["call_id"])) else {
                continue;
            };
            if let Some(name) = nonempty(&function["name"]).or_else(|| nonempty(&call["name"])) {
                names.insert(id.into(), underlying(name, &function["arguments"]));
            }
        }
    }
    names
}
pub fn current_turn_messages(messages: &[Value], offset: usize) -> &[Value] {
    messages.get(offset..).unwrap_or_else(|| {
        messages
            .iter()
            .rposition(|m| m["role"] == "user")
            .map_or(&[][..], |i| &messages[i..])
    })
}
fn absolute(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with('/')
        || path.starts_with("\\\\")
        || (b.len() > 2
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'/' | b'\\'))
}
fn basename(path: &str) -> Option<String> {
    let base = path
        .trim()
        .trim_matches(['\x60', '"', '\''])
        .rsplit(['/', '\\'])
        .next()?
        .to_ascii_lowercase();
    let (stem, ext) = base.rsplit_once('.')?;
    let id = stem.strip_prefix("computer_use_")?;
    (id.len() == 32
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && matches!(ext, "png" | "jpg" | "jpeg"))
    .then_some(base)
}
fn register(path: &str, out: &mut HashMap<String, String>) {
    if !absolute(path) || path.chars().any(char::is_control) || path.contains("MEDIA:") {
        return;
    }
    if let Some(key) = basename(path) {
        out.insert(key, path.into());
    }
}
fn captures(content: &Value, depth: u8, out: &mut HashMap<String, String>) {
    if depth > 24 {
        return;
    }
    match content {
        Value::String(s) => {
            let text = s.trim();
            if text.starts_with(['{', '[']) {
                if let Ok(v) = serde_json::from_str::<Value>(text) {
                    captures(&v, depth + 1, out)
                }
                return;
            }
            let prefix = "(shareable screenshot saved to ";
            for line in text.lines() {
                let lower = line.to_ascii_lowercase();
                for (start, _) in lower.match_indices(prefix) {
                    let tail = &line[start + prefix.len()..];
                    for (end, _) in tail.match_indices(')') {
                        let path = tail[..end].trim();
                        if basename(path).is_some() {
                            register(path, out);
                            break;
                        }
                    }
                }
            }
        }
        Value::Array(v) => {
            for item in v {
                captures(item, depth + 1, out)
            }
        }
        Value::Object(_) => {
            for holder in [content, &content["meta"]] {
                if let Some(path) = nonempty(&holder["screenshot_path"]) {
                    register(path, out)
                }
            }
            for key in ["content", "text", "text_summary", "summary"] {
                if let Some(nested) = content.get(key) {
                    captures(nested, depth + 1, out)
                }
            }
        }
        _ => {}
    }
}
pub fn canonical_capture_paths(turn: &[Value]) -> HashMap<String, String> {
    let names = tool_name_by_call_id(turn);
    let mut out = HashMap::new();
    for msg in turn
        .iter()
        .filter(|m| m["role"] == "tool" || m["role"] == "function")
    {
        let id = nonempty(&msg["tool_call_id"]).or_else(|| nonempty(&msg["call_id"]));
        let name = nonempty(&msg["name"])
            .or_else(|| nonempty(&msg["tool_name"]))
            .or_else(|| id.and_then(|i| names.get(i).map(String::as_str)));
        if name == Some("computer_use") {
            captures(&msg["content"], 0, &mut out)
        }
    }
    out
}
/// The gateway extractor must supply byte ranges for deliverable MEDIA paths, excluding code and quoted examples.
pub fn repair_explicit_computer_use_media_paths(
    response: &str,
    messages: &[Value],
    history_offset: usize,
    extract: impl FnOnce(&str) -> Vec<std::ops::Range<usize>>,
) -> String {
    if !response.contains("MEDIA:") {
        return response.to_owned();
    }
    let paths = canonical_capture_paths(current_turn_messages(messages, history_offset));
    if paths.is_empty() {
        return response.to_owned();
    }
    let mut spans = extract(response);
    spans.sort_unstable_by_key(|r| r.start);
    let mut end = response.len();
    let mut repaired = response.to_owned();
    for span in spans.into_iter().rev() {
        if span.end > end {
            continue;
        }
        let Some(original) = response.get(span.clone()) else {
            continue;
        };
        let Some(key) = basename(original) else {
            continue;
        };
        let Some(canonical) = paths.get(&key) else {
            continue;
        };
        let prefix = response[..span.start].trim_end_matches(['\x60', '"', '\'', ' ', '\t']);
        if !prefix.ends_with("MEDIA:") {
            continue;
        }
        end = span.start;
        repaired.replace_range(span, canonical);
    }
    repaired
}

crate::native::inputs::fields! {
    Msg {
        call_id || "",
        content,
        name,
        role,
        tool_call_id,
        tool_calls || [],
        tool_name,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        call_id,
        function || {},
        id,
        name || "",
    }
    Content {
        meta,
    }
    Function {
        arguments,
        name,
    }
}

crate::native::inputs::required! {
    Holder {
        screenshot_path,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Call {
        id_or_call_id ["id", "call_id"],
    }
    Msg {
        name_or_tool_name ["name", "tool_name"],
        tool_call_id_or_call_id ["tool_call_id", "call_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Holder {
        screenshot_path,
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_not_assistant ["role"] ne => "assistant",
    }
}
