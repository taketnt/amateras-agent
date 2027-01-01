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
        let hits = self.matching_slots(row, false)?;
        match hits.as_slice() {
            [slot] => Some(*slot),
            _ => None,
        }
    }

    fn matching_slots(&self, row: &Value, wire: bool) -> Option<Vec<usize>> {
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
        let unique_id = hits.len() == 1;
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
        // A single unambiguous wire ID may carry a stale display name.
        // Durable ownership checks still require a matching name.
        if wire
            && unique_id
            && hits.len() == 1
            && !projected
            && row["tool_name"].as_str().is_none_or(str::is_empty)
        {
            return Some(hits);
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
        Some(hits)
    }
}

/// Match a projected notice to an unclaimed call. Walk alternating paths
/// iteratively, so a long replayed batch cannot exhaust the call stack.
fn assign_notice(start: usize, edges: &[Vec<usize>], owners: &mut [Option<usize>]) {
    let mut queue = std::collections::VecDeque::from([start]);
    let mut via = HashMap::new();
    let mut visited = HashSet::from([start]);
    while let Some(row) = queue.pop_front() {
        for &slot in &edges[row] {
            if let Some(other) = owners[slot] {
                if visited.insert(other) {
                    via.insert(other, (row, slot));
                    queue.push_back(other);
                }
            } else {
                owners[slot] = Some(row);
                let mut cur = row;
                while let Some(&(parent, prev)) = via.get(&cur) {
                    owners[prev] = Some(parent);
                    cur = parent;
                }
                return;
            }
        }
    }
}

impl Batch<'_> {
    fn wire_owners(&self, results: &[Value], representatives: &[usize]) -> Vec<Option<usize>> {
        let mut owners = vec![None; self.calls.len()];
        let mut notices = Vec::new();
        for (index, result) in results.iter().enumerate() {
            if result["_projected_orphan"] == true {
                notices.push(index);
                continue;
            }
            let Some(hits) = self.matching_slots(result, true) else {
                continue;
            };
            let Some(&first) = hits.first() else {
                continue;
            };
            let slot = representatives[first];
            // Never infer ownership from arrival order when two distinct
            // occurrences could have produced the same receipt.
            if hits.iter().all(|&i| representatives[i] == slot) {
                owners[slot].get_or_insert(index);
            }
        }
        if notices.is_empty() {
            return owners;
        }
        let mut edges = vec![Vec::new(); results.len()];
        for &index in &notices {
            let mut hits = self
                .matching_slots(&results[index], true)
                .unwrap_or_default();
            hits.iter_mut()
                .for_each(|slot| *slot = representatives[*slot]);
            hits.sort_unstable();
            hits.dedup();
            hits.retain(|&slot| owners[slot].is_none());
            if let Some(&first) = hits.first() {
                let origin = &self.calls[first];
                if hits.iter().all(|&i| {
                    self.calls[i].uid == origin.uid
                        && (origin.uid.is_some() || self.calls[i].variants == origin.variants)
                }) {
                    edges[index] = hits;
                }
            }
        }
        notices.sort_by_key(|&row| edges[row].len());
        for index in notices {
            assign_notice(index, &edges, &mut owners);
        }
        owners
    }

    /// Map each occurrence to its receipt, keeping real receipts ahead of
    /// projected ones. A missing effect is a warning, never permission to retry.
    pub(super) fn replay_results(
        &self,
        mut results: Vec<Value>,
        durable: bool,
    ) -> Vec<Option<Value>> {
        let reps = self.representatives();
        let owners = self.wire_owners(&results, &reps);
        self.calls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if reps[i] != i {
                    return None;
                }
                if let Some(index) = owners[i] {
                    return Some(results[index].take());
                }
                if !durable || c.primary.is_empty() {
                    return None;
                }
                self.missing_notice(i, c, &reps)
            })
            .collect()
    }

    fn missing_notice(&self, i: usize, c: &Candidate<'_>, reps: &[usize]) -> Option<Value> {
        let name = c.names.first()?;
        if matches_no_effect_tool_names(name) {
            return None;
        }
        let target = c.names.get(1).unwrap_or(name);
        let mut notice = serde_json::json!({
            "role":"tool","tool_call_id":c.primary,"tool_name":target,
            "content":"[Orphan recovery: this tool may have executed before Amateras stopped; its effect is UNKNOWN. Inspect current state before retrying.]",
            "effect_disposition":"unknown","_db_persisted":true,"_projected_orphan":true
        });
        if let Some(uid) = c.uid {
            notice[TOOL_CALL_UID] = uid.into();
        }
        // Prefer a unique bare id, otherwise try the stored composite
        // aliases. Do not invent ownership for an ambiguous receipt.
        let mut aliases = c
            .variants
            .iter()
            .copied()
            .filter(|id| *id != c.primary && !id.contains('|'))
            .collect::<Vec<_>>();
        aliases.sort_unstable();
        for alias in std::iter::once(None).chain(aliases.into_iter().map(Some)) {
            if let Some(second) = alias {
                notice["tool_call_id"] = format!("{}|{}", c.primary, second).into();
            }
            if self
                .matching_slots(&notice, true)
                .is_some_and(|hits| !hits.is_empty() && hits.iter().all(|&j| reps[j] == i))
            {
                return Some(notice);
            }
        }
        None
    }

    fn representatives(&self) -> Vec<usize> {
        let mut groups = HashMap::new();
        self.calls
            .iter()
            .enumerate()
            .map(|(index, c)| {
                let mut variants = c.variants.iter().copied().collect::<Vec<_>>();
                variants.sort_unstable();
                let names = &c.names;
                *groups
                    .entry((c.primary, variants, c.uid, names))
                    .or_insert(index)
            })
            .collect()
    }

    fn wire_ids(&self, raw: &[Value], representatives: &[usize]) -> Vec<Option<(String, bool)>> {
        let mut used: HashSet<String> = self.by_id.keys().map(|id| id.to_string()).collect();
        let mut seen = HashSet::new();
        let mut counters = HashMap::new();
        self.calls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if representatives[i] != i || c.primary.is_empty() {
                    return None;
                }
                if seen.insert(c.primary) {
                    let shared = c.variants.iter().any(|id| {
                        self.by_id[id]
                            .iter()
                            .any(|&other| representatives[other] != i)
                    });
                    let id = if shared {
                        c.primary
                    } else {
                        raw[i]["id"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(c.primary)
                    };
                    return Some((id.to_owned(), shared));
                }
                // Keep occurrence UIDs private. Numeric aliases are stable for
                // the same transcript and cannot collide with existing variants.
                let next = counters.entry(c.primary).or_insert(1);
                loop {
                    let alias = format!("{}__{}", c.primary, *next);
                    *next += 1;
                    if used.insert(alias.clone()) {
                        return Some((alias, true));
                    }
                }
            })
            .collect()
    }
}

/// Prepare one assistant frame and its consecutive results for sending.
/// The caller supplies owned wire copies. A missing receipt becomes a
/// placeholder rather than a request to execute a tool again.
pub fn alias_duplicate_occurrence_wire_ids(
    assistant: &mut Value,
    results: Vec<Value>,
) -> Vec<Value> {
    let Some(calls) = assistant["tool_calls"].as_array() else {
        return vec![];
    };
    // Avoid the ownership graph for an already ordered, unique batch.
    if super::plain_batches::matches_run(assistant, calls, results.iter())
        && calls.iter().zip(&results).all(|(c, r)| {
            c["id"] == r["tool_call_id"]
                && r["name"]
                    .as_str()
                    .is_none_or(|n| n.is_empty() || c["function"]["name"] == n)
        })
    {
        return results;
    }
    let batch = Batch::new(assistant, calls);
    let reps = batch.representatives();
    let owners = batch.wire_owners(&results, &reps);
    let ids = batch.wire_ids(calls, &reps);
    let mut selected = vec![None; results.len()];
    let mut missing = Vec::new();
    let mut kept = Vec::new();
    let Some(Value::Array(calls)) = assistant.get_mut("tool_calls") else {
        return vec![];
    };

    for (index, (mut call, id)) in std::mem::take(calls).into_iter().zip(ids).enumerate() {
        let Some((id, shared)) = id else {
            continue;
        };
        if shared || call["id"] != id {
            call["id"] = Value::String(id.clone());
            if let Some(map) = call.as_object_mut() {
                map.remove("response_item_id");
                if map.contains_key("call_id") {
                    map.insert("call_id".into(), Value::String(id.clone()));
                }
            }
        }

        let name = call["function"]["name"].clone();
        if let Some(row) = owners[index] {
            selected[row] = Some((id, name));
        } else {
            missing.push((id, name));
        }
        kept.push(call);
    }
    *calls = kept;
    let mut paired = Vec::new();
    for (mut row, assignment) in results.into_iter().zip(selected) {
        let Some((id, name)) = assignment else {
            continue;
        };
        row["tool_call_id"] = id.into();
        if row["name"].as_str().is_some_and(|s| !s.is_empty()) && name.is_string() {
            row["name"] = name;
        }
        paired.push(row);
    }
    missing.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, name) in missing {
        paired.push(serde_json::json!({"role":"tool","tool_call_id":id,"name":name,"content":"[Result unavailable — see context summary above]"}));
    }
    paired
}

pub fn matches_provisional_finish_reasons(value: &str) -> bool {
    matches!(value, "verification_required" | "verify_hook_continue")
}

pub fn matches_no_effect_tool_names(value: &str) -> bool {
    matches!(
        value,
        "read_file"
            | "search_files"
            | "session_search"
            | "skill_view"
            | "skills_list"
            | "web_extract"
            | "web_search"
            | "vision_analyze"
            | "browser_snapshot"
            | "browser_get_images"
            | "browser_console"
            | "read_terminal"
            | "read_window_below"
            | "kanban_show"
            | "kanban_list"
            | "kanban_attachments"
    )
}

crate::native::inputs::fields! {
    Msg {
        projected_orphan ["_projected_orphan"],
        role,
        tool_call_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        db_persisted ["_db_persisted"],
        name,
        role,
        tool_call_id,
        tool_name,
    }
}

crate::native::inputs::required! {
    Entry {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Aliased {
        call_id ["call_id"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        tool_name_or_name ["tool_name", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Nxt {
        finish_reason,
        role,
        tool_calls,
    }
}

crate::native::inputs::assign! {
    Aliased {
        set_call_id ["call_id"],
        set_id ["id"],
    }
}

crate::native::inputs::checks! {
    Msg {
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
    }
    Nxt {
        role_is_assistant ["role"] eq => "assistant",
    }
    Row {
        has_db_persisted ["_db_persisted"] truthy,
        role_is_not_tool ["role"] ne => "tool",
    }
}

#[cfg(test)]
mod wire_ownership_tests {
    use super::*;
    use serde_json::json;
    fn call(id: &str, name: &str) -> Value {
        json!({"id":id,"function":{"name":name,"arguments":"{}"}})
    }
    fn receipt(id: &str, text: &str) -> Value {
        json!({"role":"tool","tool_call_id":id,"content":text})
    }
    fn frame(calls: Vec<Value>) -> Value {
        json!({"role":"assistant","tool_calls":calls})
    }
    fn missing(row: &Value) -> bool {
        row["content"]
            .as_str()
            .is_some_and(|s| s.starts_with("[Result unavailable"))
    }
    #[test]
    fn ordered_batch_is_unchanged() {
        let mut row = frame(vec![call("a", "one"), call("b", "two")]);
        let saved = row.clone();
        let run = vec![receipt("a", "A"), receipt("b", "B")];
        assert_eq!(
            alias_duplicate_occurrence_wire_ids(&mut row, run.clone()),
            run
        );
        assert_eq!(saved, row);
    }
    #[test]
    fn same_call_replayed_once() {
        let mut row = frame(vec![call("a", "one"), call("a", "one")]);
        let results = alias_duplicate_occurrence_wire_ids(
            &mut row,
            vec![receipt("a", "first"), receipt("a", "duplicate")],
        );
        assert_eq!(results, vec![receipt("a", "first")]);
        assert_eq!(row["tool_calls"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn name_distinguishes_same_primary() {
        let mut row = frame(vec![call("same", "one"), call("same", "two")]);
        let mut a = receipt("same", "A");
        a["name"] = json!("one");
        let mut b = receipt("same", "B");
        b["name"] = json!("two");
        let results = alias_duplicate_occurrence_wire_ids(&mut row, vec![b, a]);
        assert_eq!(results[0]["tool_call_id"], row["tool_calls"][1]["id"]);
        assert_eq!(results[1]["tool_call_id"], "same");
        assert_ne!(results[0]["tool_call_id"], "same");
    }
    #[test]
    fn ambiguous_receipt_does_not_choose_the_first_call() {
        let mut row = frame(vec![call("same", "one"), call("same", "two")]);
        let results =
            alias_duplicate_occurrence_wire_ids(&mut row, vec![receipt("same", "unknown")]);
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(missing));
    }
    #[test]
    fn repeated_primary_with_distinct_secondary() {
        let mut a = call("item-a", "find");
        a["call_id"] = json!("call");
        let mut b = call("item-b", "find");
        b["call_id"] = json!("call");
        let mut row = frame(vec![a, b]);
        let results = alias_duplicate_occurrence_wire_ids(
            &mut row,
            vec![receipt("call|item-b", "B"), receipt("item-a", "A")],
        );
        for (i, r) in results.iter().rev().enumerate() {
            assert_eq!(r["tool_call_id"], row["tool_calls"][i]["id"]);
            assert_eq!(r["tool_call_id"], row["tool_calls"][i]["call_id"]);
        }
        assert_eq!(results[0]["content"], "B");
        assert_eq!(results[1]["content"], "A");
    }
    #[test]
    fn shared_secondary_is_not_a_receipt() {
        let mut a = call("a", "one");
        a["response_item_id"] = json!("item");
        let mut b = call("b", "two");
        b["response_item_id"] = json!("item");
        let mut row = frame(vec![a, b]);
        let results = alias_duplicate_occurrence_wire_ids(
            &mut row,
            vec![
                receipt("item", "ambiguous"),
                receipt("b", "B"),
                receipt("a", "A"),
            ],
        );
        assert_eq!(results, vec![receipt("b", "B"), receipt("a", "A")]);
        assert!(row["tool_calls"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("response_item_id").is_none()));
    }
    #[test]
    fn forged_composite_does_not_join_different_calls() {
        let mut row = frame(vec![call("a", "one"), call("b", "two")]);
        let results = alias_duplicate_occurrence_wire_ids(
            &mut row,
            vec![receipt("a|b", "mixed"), receipt("b|b", "bad")],
        );
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(missing));
    }
    #[test]
    fn reserves_existing_aliases() {
        let mut row = frame(vec![
            call("a", "one"),
            call("a", "two"),
            call("a__1", "three"),
        ]);
        let results = alias_duplicate_occurrence_wire_ids(&mut row, vec![]);
        assert_eq!(row["tool_calls"][1]["id"], "a__2");
        assert_eq!(results.len(), 3);
        assert_eq!(results[1]["tool_call_id"], "a__1");
    }
    #[test]
    fn null_uid_slot_consumes_its_position() {
        let mut row = frame(vec![call("a", "same"), call("a", "same")]);
        row[TOOL_CALL_UIDS] = json!({"a":[null,"second"]});
        let mut r = receipt("a", "owned");
        r[TOOL_CALL_UID] = json!("second");
        let results = alias_duplicate_occurrence_wire_ids(&mut row, vec![r]);
        assert_eq!(results[0]["content"], "owned");
        assert_eq!(results[0]["tool_call_id"], row["tool_calls"][1]["id"]);
        assert!(missing(&results[1]));
    }
    #[test]
    fn contradicting_uid_is_rejected() {
        let mut row = frame(vec![call("a", "same")]);
        row[TOOL_CALL_UIDS] = json!({"a":"one"});
        let mut r = receipt("a", "not ours");
        r[TOOL_CALL_UID] = json!("two");
        let results = alias_duplicate_occurrence_wire_ids(&mut row, vec![r]);
        assert!(missing(&results[0]));
    }
    #[test]
    fn projected_notice_yields_to_actual_result() {
        let mut row = frame(vec![call("a", "one")]);
        let mut notice = receipt("a", "projected");
        notice["_projected_orphan"] = json!(true);
        let results =
            alias_duplicate_occurrence_wire_ids(&mut row, vec![notice, receipt("a", "real")]);
        assert_eq!(results, vec![receipt("a", "real")]);
    }
    #[test]
    fn projected_notices_can_move_along_an_alternating_path() {
        let edges = vec![vec![0, 1], vec![1, 2], vec![0]];
        let mut owners = vec![None; 3];
        for row in 0..3 {
            assign_notice(row, &edges, &mut owners);
        }
        assert_eq!(owners, vec![Some(2), Some(0), Some(1)]);
    }
    #[test]
    fn stale_display_name_does_not_change_durable_matching() {
        let mut row = frame(vec![call("id", "lookup")]);
        let mut r = receipt("id", "ok");
        r["name"] = json!("before");
        let batch = Batch::new(&row, row["tool_calls"].as_array().unwrap());
        assert_eq!(batch.unique_slot(&r), None);
        let results = alias_duplicate_occurrence_wire_ids(&mut row, vec![r]);
        assert_eq!(results[0]["name"], "lookup");
        assert_eq!(results[0]["content"], "ok");
    }
}
