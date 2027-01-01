//! Review staged writes against a snapshot. Planning never changes the source entries.
use crate::approval::threat_patterns::first_threat_message;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const ENTRY_DELIMITER: &str = "\n§\n";
pub fn disk_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}
pub fn parse_entries(raw: &str) -> Vec<String> {
    disk_text(raw)
        .split(ENTRY_DELIMITER)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
pub fn as_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(rows) => rows.iter().map(as_text).collect::<Vec<_>>().join("\n"),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => value.to_string(),
    }
}
pub fn operations(payload: &Value) -> &[Value] {
    if payload["action"] == "batch" {
        payload["operations"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    } else {
        std::slice::from_ref(payload)
    }
}
fn unique_span(entry: &str, span: &str) -> bool {
    if span.is_empty() {
        return false;
    }
    let Some(index) = entry.find(span) else {
        return false;
    };
    !entry[index + span.chars().next().unwrap().len_utf8()..].contains(span)
}
fn content(op: &Value) -> String {
    let value = as_text(&op["content"]);
    if value.is_empty() {
        as_text(&op["new_text"])
    } else {
        value
    }
}
fn preview_one(op: &Value, target: &str, entries: &mut Vec<String>, singleton: bool) -> Value {
    let action = as_text(&op["action"]);
    let matched = as_text(&op["matched_entry"]);
    let old = as_text(&op["old_text"]);
    let raw = content(op);
    let mut pinned = !matched.is_empty();
    let index = entries.iter().position(|s| pinned && *s == matched);
    let mut stale = pinned && index.is_none();
    let mut old_text = (!op["old_text"].is_null()).then_some(old.as_str());
    let mut before = if pinned {
        Some(matched.as_str())
    } else {
        old_text
    };
    let after: Option<String>;
    let new_text: Option<String>;
    match action.as_str() {
        "add" | "replace" => {
            let value = if singleton {
                disk_text(raw.trim())
            } else {
                raw.trim().to_owned()
            };
            if action == "add" {
                pinned = true;
                stale = false;
                before = None;
                old_text = None;
                if !value.is_empty() && !entries.contains(&value) {
                    entries.push(value.clone())
                }
            } else if let Some(i) = index.filter(|_| !value.is_empty()) {
                entries[i] = value.clone()
            }
            after = Some(value.clone());
            new_text = Some(value);
        }
        "remove" => {
            if let Some(i) = index {
                entries.remove(i);
            }
            after = None;
            new_text = None;
        }
        "patch" => {
            old_text = Some(&old);
            if !pinned {
                before = Some(&old)
            }
            let valid = unique_span(&matched, &old);
            let mut patched = if valid {
                matched.replacen(&old, &raw, 1)
            } else if pinned {
                matched.clone()
            } else {
                raw.clone()
            };
            if singleton && valid {
                patched = disk_text(patched.trim())
            }
            if let Some(i) = index.filter(|_| valid) {
                entries[i] = patched.clone()
            }
            after = Some(patched);
            new_text = Some(raw.clone());
        }
        _ => {
            if !pinned {
                before = Some(&raw)
            }
            after = (!raw.is_empty()).then(|| raw.clone());
            new_text = after.clone()
        }
    }
    json!({"action":action,"target":target,"before":before,"after":after,"old_text":old_text,"new_text":new_text,"pinned":pinned,"stale":stale})
}

#[derive(Default)]
pub struct LiveEntries {
    snapshots: BTreeMap<String, Result<Vec<String>, u16>>,
}
impl LiveEntries {
    pub fn preview(
        &mut self,
        payload: &Value,
        mut load: impl FnMut(&str) -> Result<Vec<String>, u16>,
    ) -> Result<Vec<Value>, u16> {
        let raw = as_text(&payload["target"]);
        let target = if raw.is_empty() { "memory" } else { &raw };
        let mut working = BTreeMap::new();
        let ops = operations(payload);
        let mut previews = Vec::new();
        for op in ops {
            let own = as_text(&op["target"]);
            let key = if own.is_empty() { target } else { &own };
            if !matches!(key, "memory" | "user") {
                return Err(400);
            }
            let entries = self
                .snapshots
                .entry(key.to_owned())
                .or_insert_with(|| load(key))
                .as_ref()
                .map_err(|e| *e)?;
            let list = working
                .entry(key.to_owned())
                .or_insert_with(|| entries.clone());
            previews.push(preview_one(op, key, list, ops.len() == 1));
        }
        Ok(previews)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryPlan {
    pub entries: Vec<String>,
    pub unchanged: Vec<usize>,
    pub characters: usize,
}
fn validate_content(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err("Empty memory entry".into());
    }
    if let Some(error) = first_threat_message(value, "strict")? {
        return Err(error);
    }
    Ok(())
}
/// Call while holding the profile write lease, after checking authorization and target enablement.
pub fn plan_pending(payload: &Value, live: &[String], limit: usize) -> Result<MemoryPlan, String> {
    let target = payload["target"]
        .as_str()
        .filter(|t| matches!(*t, "memory" | "user"))
        .ok_or("Invalid memory target")?;
    let ops = operations(payload);
    if ops.is_empty() {
        return Err("Empty operations".into());
    }
    let mut working = live.to_vec();
    let mut unchanged = Vec::new();
    for (n, op) in ops.iter().enumerate() {
        if !op["target"].is_null() && op["target"] != target {
            return Err("Mixed memory targets".into());
        }
        for field in ["matched_entry", "content", "new_text", "old_text"] {
            if !op[field].is_null() && !op[field].is_string() {
                return Err(format!("Invalid {field}"));
            }
        }
        let action = op["action"].as_str().ok_or("Missing action")?;
        if !matches!(action, "add" | "replace" | "remove" | "patch") {
            return Err("Unknown memory operation".into());
        }
        let count = working.len();
        let preview = preview_one(op, target, &mut working, ops.len() == 1);
        if preview["pinned"] != true {
            return Err("Unpinned memory entry".into());
        }
        if preview["stale"] == true {
            return Err("Entry changed since review".into());
        }
        if action == "patch" {
            let before = preview["before"].as_str().unwrap_or_default();
            let old = preview["old_text"].as_str().unwrap_or_default();
            if !unique_span(before, old) {
                return Err("Patch requires one exact span".into());
            }
            if preview["after"] == preview["before"] {
                return Err("Patch changes nothing".into());
            }
        }
        if let Some(value) = preview["after"].as_str() {
            validate_content(value)?
        }
        if action == "add" && working.len() == count {
            unchanged.push(n + 1)
        }
    }
    let mut seen = BTreeSet::new();
    let entries = working
        .iter()
        .map(|s| disk_text(s))
        .filter(|s| seen.insert(s.clone()))
        .collect::<Vec<_>>();
    for rows in [
        entries.iter().map(String::as_str).collect::<Vec<_>>(),
        entries.iter().map(|s| s.trim()).collect(),
    ] {
        let joined = rows.join(ENTRY_DELIMITER);
        if !rows.is_empty() && joined.split(ENTRY_DELIMITER).ne(rows) {
            return Err("Invalid memory separator".into());
        }
    }
    let characters = entries.join(ENTRY_DELIMITER).chars().count();
    if characters > limit {
        return Err(format!("Memory limit exceeded ({characters}/{limit})"));
    }
    Ok(MemoryPlan {
        entries,
        unchanged,
        characters,
    })
}
