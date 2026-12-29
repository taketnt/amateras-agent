//! Resolve a delegated transcript using an authorized snapshot of session rows.
use serde_json::Value;
use std::collections::BTreeSet;
pub const SUBAGENT_ID_KEY: &str = "_subagent_id";
fn parent(row: &Value) -> Option<&str> {
    row["parent_session_id"].as_str().filter(|s| !s.is_empty())
}
fn continues(row: &Value, rows: &Value) -> bool {
    let Some(p) = parent(row) else { return false };
    row["source"] != "tool"
        && rows[p]["end_reason"] == "compression"
        && ["_branched_from", "_delegate_from", "_reset_from"]
            .iter()
            .all(|k| row["model_config"][*k] != p)
}
pub fn owns(rows: &Value, start: &str, ancestors: &[&str]) -> bool {
    let mut cursor = start.to_owned();
    let mut seen = BTreeSet::new();
    while !cursor.is_empty() && seen.insert(cursor.clone()) {
        let row = &rows[cursor.as_str()];
        if !row.is_object() {
            return false;
        }
        if ancestors.contains(&cursor.as_str()) {
            return true;
        }
        let Some(p) = parent(row) else { return false };
        if row["model_config"]["_delegate_from"] != p && !continues(row, rows) {
            return false;
        }
        cursor = p.to_owned();
    }
    false
}
pub fn stored_child_session<'a>(
    rows: &Value,
    candidates: &'a [String],
    subagent: &str,
    ancestors: &[&str],
) -> Option<&'a str> {
    if subagent.is_empty() || ancestors.is_empty() {
        return None;
    }
    let owned: Vec<&str> = candidates
        .iter()
        .map(String::as_str)
        .filter(|id| {
            rows[*id]["model_config"][SUBAGENT_ID_KEY] == subagent && owns(rows, id, ancestors)
        })
        .collect();
    let mut continued = BTreeSet::new();
    for id in &owned {
        let row = &rows[*id];
        if continues(row, rows) {
            if let Some(p) = parent(row) {
                continued.insert(p);
            }
        }
    }
    owned.into_iter().find(|id| !continued.contains(*id))
}
