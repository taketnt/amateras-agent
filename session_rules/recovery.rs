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

use super::turns::{
    coalesce_tool_call_id, ordered_tool_call_uids, tool_call_id_variants, tool_result_id_variants,
    TOOL_CALL_UID, TOOL_CALL_UIDS,
};
use std::collections::{HashMap, HashSet};

struct Candidate<'a> {
    primary: &'a str,
    variants: HashSet<&'a str>,
    uid: Option<&'a str>,
    names: Vec<String>,
}

/// A result may only refer to calls in the immediately preceding assistant row.
pub(super) struct Batch<'a> {
    calls: Vec<Candidate<'a>>,
    by_id: HashMap<&'a str, Vec<usize>>,
}

impl<'a> Batch<'a> {
    pub(super) fn new(assistant: &'a Value, calls: &'a [Value]) -> Self {
        let mut by_id: HashMap<&str, Vec<usize>> = HashMap::new();
        let uids = ordered_tool_call_uids(calls, &assistant[TOOL_CALL_UIDS]);
        let calls = calls
            .iter()
            .zip(uids)
            .enumerate()
            .map(|(i, (call, uid))| {
                let variants = tool_call_id_variants(call);
                for &id in &variants {
                    by_id.entry(id).or_default().push(i);
                }
                Candidate {
                    primary: coalesce_tool_call_id(call),
                    variants,
                    uid,
                    names: call_names(call),
                }
            })
            .collect();
        Self { calls, by_id }
    }

    pub(super) fn unique_slot(&self, row: &Value) -> Option<usize> {
        let raw = row["tool_call_id"].as_str()?.trim();
        let variants = tool_result_id_variants(&row["tool_call_id"]);
        let projected = row["_projected_orphan"] == true;
        let mut hits = if let Some((left, right)) = raw.split_once('|') {
            let (left, right) = (left.trim(), right.trim());
            if left.is_empty() || right.is_empty() || right.contains('|') || left == right {
                return None;
            }
            // Never splice the primary id of one call to another call's secondary id.
            self.by_id
                .get(left)?
                .iter()
                .copied()
                .filter(|&i| {
                    let c = &self.calls[i];
                    c.primary == left
                        && (c.variants.contains(right)
                            || (c.variants.len() == 1 && !self.by_id.contains_key(right)))
                })
                .collect::<Vec<_>>()
        } else {
            self.by_id.get(raw)?.clone()
        };
        let first = self.calls[*hits.first()?].primary;
        if !projected && hits.iter().any(|&i| self.calls[i].primary != first) {
            return None;
        }
        let uid = row[TOOL_CALL_UID].as_str().filter(|s| !s.is_empty());
        if uid.is_some() && hits.iter().any(|&i| self.calls[i].uid.is_some()) {
            hits.retain(|&i| self.calls[i].uid == uid);
        } else if projected && hits.iter().any(|&i| self.calls[i].uid.is_none()) {
            hits.retain(|&i| self.calls[i].uid.is_none());
        }
        if let Some(name) = ["tool_name", "name"]
            .into_iter()
            .find_map(|k| row[k].as_str().filter(|s| !s.is_empty()))
        {
            hits.retain(|&i| {
                let names = &self.calls[i].names;
                names.is_empty() || names.iter().any(|n| n == canonical_name(name))
            });
        }
        if projected && hits.len() > 1 && hits.iter().any(|&i| self.calls[i].variants == variants) {
            hits.retain(|&i| self.calls[i].variants == variants);
        }
        match hits.as_slice() {
            [slot] => Some(*slot),
            _ => None,
        }
    }
}
