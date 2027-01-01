//! Reconstruct what the current prompt and completed writes already conveyed.
//! Read-only comparison. Notes live in api_content, separate from user text.
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
const HEAD:&str="[System: Saved memory changed after you last saw it in this conversation. What changed is listed below and supersedes the earlier copy.]";
const LABELS: [(&str, &str, &str); 2] = [
    ("memory", "memory", "MEMORY (your personal notes)"),
    ("user", "user profile", "USER PROFILE (who the user is)"),
];
const VERBS: [&str; 4] = [
    "Added to",
    "Removed from",
    "Changed in",
    "Everything now in",
];
pub type Entries = BTreeMap<String, Vec<String>>;
fn entries_in_prompt(prompt: &str, title: &str) -> Option<Vec<String>> {
    let line = "═".repeat(46);
    let prefix = format!("{line}\n{title} [");
    let Some((_, tail)) = prompt.rsplit_once(&prefix) else {
        return Some(vec![]);
    };
    let (header, text) = tail.split_once(&format!(" chars]\n{line}\n"))?;
    let (_, numbers) = header.split_once("% — ")?;
    let n = numbers
        .split_once('/')?
        .0
        .replace(',', "")
        .parse::<usize>()
        .ok()?;
    let data = text.chars().take(n).collect::<String>();
    if data.chars().count() != n {
        return None;
    }
    Some(data.split("\n§\n").map(str::to_owned).collect())
}
fn parse_line(line: &str) -> Option<(&'static str, usize, &str)> {
    let (heading, data) = line.split_once(": ")?;
    for (key, label, _) in LABELS {
        if let Some(verb) = heading.strip_suffix(&format!(" {label}")) {
            return Some((key, VERBS.iter().position(|s| *s == verb)?, data));
        }
    }
    None
}
fn notes(text: &str) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for (i, _) in text.match_indices(HEAD) {
        let mut end = i + HEAD.len();
        while let Some(rest) = text[end..].strip_prefix('\n') {
            let line = rest.split('\n').next().unwrap_or("");
            if parse_line(line).is_none() {
                break;
            }
            end += 1 + line.len();
        }
        if end > i + HEAD.len() && out.last().is_none_or(|&(_, last)| last <= i) {
            out.push((i, end))
        }
    }
    out
}
pub fn without_memory_note(text: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (start, end) in notes(text) {
        let before = &text[last..start];
        let before = before.strip_suffix('\n').unwrap_or(before);
        out.push_str(before.strip_suffix('\n').unwrap_or(before));
        last = end;
    }
    out.push_str(&text[last..]);
    out
}
fn typed_text(message: &Value) -> String {
    match &message["content"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|p| p.as_str().or_else(|| p["text"].as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
pub fn drop_superseded_notes(messages: &mut [Value]) {
    for row in messages {
        if row["role"] != "user" {
            continue;
        }
        let Some(side) = row["api_content"].as_str() else {
            continue;
        };
        let typed = typed_text(row);
        if !notes(side)
            .iter()
            .any(|&(a, b)| !typed.contains(&side[a..b]))
        {
            continue;
        }
        if row["content"].is_array() {
            if let Some(o) = row.as_object_mut() {
                o.remove("api_content");
            }
        } else {
            let stripped = without_memory_note(side);
            row["api_content"] = json!(stripped)
        }
    }
}
pub fn wire_content(content: &Value, sidecar: &str) -> Value {
    let Some(items) = content.as_array() else {
        return json!(sidecar);
    };
    let mut items = items.clone();
    if let Some(&(a, b)) = notes(sidecar).last() {
        items.push(json!({"type":"text","text":&sidecar[a..b]}))
    }
    Value::Array(items)
}
fn swap(entries: &mut Vec<String>, old: Option<&str>, new: Option<&str>) {
    let index = entries
        .iter()
        .position(|s| Some(s.as_str()) == old)
        .unwrap_or(entries.len());
    let insert = new.filter(|n| !n.is_empty() && !entries.iter().any(|s| s.as_str() == *n));
    if index < entries.len() {
        entries.remove(index);
    }
    if let Some(text) = insert {
        entries.insert(index, text.into())
    }
}
fn apply_note(known: &mut Entries, note: &str) {
    for line in note.lines().skip(1) {
        let Some((key, verb, data)) = parse_line(line) else {
            continue;
        };
        let Some(entries) = known.get_mut(key) else {
            continue;
        };
        let mut stream = serde_json::Deserializer::from_str(data).into_iter::<Value>();
        let Some(Ok(value)) = stream.next() else {
            continue;
        };
        match verb {
            0 => swap(entries, None, value.as_str()),
            1 => swap(entries, value.as_str(), None),
            2 => {
                if let Some(second) = data[stream.byte_offset()..].strip_prefix(" -> ") {
                    if let Ok(new) = serde_json::from_str::<String>(second) {
                        swap(entries, value.as_str(), Some(&new))
                    }
                }
            }
            3 => {
                if let Ok(all) = serde_json::from_value::<Vec<String>>(value) {
                    *entries = all
                }
            }
            _ => {}
        }
    }
}
fn decode(v: &Value) -> Option<Value> {
    if let Some(s) = v.as_str() {
        serde_json::Deserializer::from_str(s)
            .into_iter::<Value>()
            .next()?
            .ok()
    } else {
        Some(v.clone())
    }
}
fn disk_text(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_owned()
}
fn apply_own_write(known: &mut Entries, raw: &Value, result: &Value) {
    let (Some(args), Some(reply)) = (decode(raw), decode(result)) else {
        return;
    };
    if reply["success"] != true {
        return;
    }
    let Some(entries) = reply["target"].as_str().and_then(|s| known.get_mut(s)) else {
        return;
    };
    let batch = args["operations"].as_array().filter(|a| !a.is_empty());
    let ops = batch
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&args));
    for (i, op) in ops.iter().enumerate() {
        let saved = |many: &str, one: &str| {
            if batch.is_some() {
                reply[many][(i + 1).to_string()].as_str()
            } else {
                reply[one].as_str()
            }
        };
        let old = saved("patched_entries", "patched_entry_before")
            .or_else(|| saved("removed_entries", "removed_entry"))
            .or_else(|| saved("replaced_entries", "replaced_entry"))
            .map(disk_text);
        let new = if matches!(op["action"].as_str(), Some("add" | "replace")) {
            op["content"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| op["new_text"].as_str())
        } else {
            saved("patched_entries_after", "patched_entry_after")
        }
        .map(disk_text);
        if new != old {
            swap(entries, old.as_deref(), new.as_deref())
        }
    }
}
pub fn known_entries(prompt: &str, messages: &[Value]) -> Entries {
    let mut known = Entries::new();
    for (key, _, title) in LABELS {
        if let Some(v) = entries_in_prompt(prompt, title) {
            known.insert(key.into(), v);
        }
    }
    let mut calls = HashMap::new();
    for row in messages {
        for call in row["tool_calls"].as_array().into_iter().flatten() {
            if call["function"]["name"] == "memory" {
                if let Some(id) = call["id"].as_str().filter(|s| !s.is_empty()) {
                    calls.insert(id, &call["function"]["arguments"]);
                }
            }
        }
        if row["role"] == "tool" {
            if let Some(args) = row["tool_call_id"].as_str().and_then(|id| calls.remove(id)) {
                apply_own_write(&mut known, args, &row["content"])
            }
        } else if row["role"] == "user" {
            let typed = typed_text(row);
            let side = row["api_content"].as_str().unwrap_or("");
            for (a, b) in notes(side) {
                if !typed.contains(&side[a..b]) {
                    apply_note(&mut known, &side[a..b])
                }
            }
        }
    }
    known
}
fn similar(old: &str, new: &str) -> f64 {
    let a = old.to_lowercase();
    let b = new.to_lowercase();
    let a: HashSet<_> = a.split_whitespace().collect();
    let b: HashSet<_> = b.split_whitespace().collect();
    2.0 * a.intersection(&b).count() as f64 / (a.len() + b.len()).max(1) as f64
}
fn render(label: &str, before: &[String], after: &[String]) -> String {
    let mut seen = HashSet::new();
    let mut added: Vec<_> = after
        .iter()
        .filter(|s| !before.contains(s) && seen.insert(s.as_str()))
        .collect();
    let mut old_seen = HashSet::new();
    let mut lines = String::new();
    for old in before
        .iter()
        .filter(|s| !after.contains(s) && old_seen.insert(s.as_str()))
    {
        let mut best = None;
        let mut score = 0.0;
        for (i, item) in added.iter().enumerate() {
            let value = similar(old, item);
            if value >= 0.5 && value > score {
                score = value;
                best = Some(i)
            }
        }
        if let Some(i) = best {
            lines += &format!(
                "\nChanged in {label}: {} -> {}",
                json!(old),
                json!(added.remove(i))
            )
        } else {
            lines += &format!("\nRemoved from {label}: {}", json!(old))
        }
    }
    for item in added {
        lines += &format!("\nAdded to {label}: {}", json!(item))
    }
    let all = format!(
        "\nEverything now in {label}: [{}]",
        after
            .iter()
            .map(|v| json!(v).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    if all.chars().count() < lines.chars().count() {
        all
    } else {
        lines
    }
}
pub fn stage_memory_note(
    prompt: &str,
    messages: &[Value],
    current: &Entries,
    persist_disabled: bool,
    api_mode: &str,
) -> String {
    if prompt.is_empty() || persist_disabled || api_mode == "codex_app_server" {
        return String::new();
    }
    let known = known_entries(prompt, messages);
    let mut lines = String::new();
    for (key, label, _) in LABELS {
        if let (Some(before), Some(after)) = (known.get(key), current.get(key)) {
            lines += &render(label, before, after)
        }
    }
    if lines.is_empty() {
        lines
    } else {
        format!("{HEAD}{lines}")
    }
}

crate::native::inputs::fields! {
    Args {
        operations,
    }
    Message {
        content,
        role,
        tool_call_id,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        function,
        id,
    }
    Function {
        arguments,
        name,
    }
    Result {
        success,
        target,
    }
}

crate::native::inputs::required! {
    Message {
        api_content,
        tool_call_id,
    }
    Result {
        target,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Op {
        content_or_new_text ["content", "new_text"],
    }
    Result {
        success_or_target ["success", "target"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Message {
        api_content,
    }
    Op {
        action,
        content,
        new_text || "",
    }
}

crate::native::inputs::assign! {
    Message {
        set_api_content ["api_content"],
    }
}

crate::native::inputs::checks! {
    Function {
        name_is_memory ["name"] eq => "memory",
    }
    Message {
        role_is_tool ["role"] eq => "tool",
        role_is_user ["role"] eq => "user",
    }
    Result {
        has_success ["success"] truthy,
    }
}
