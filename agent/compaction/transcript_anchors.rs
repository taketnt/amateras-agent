//! Preserve the active user request and last visible reply without
//! reintroducing ambiguous tool results or breaking role alternation.
pub use super::row_kinds::is_real_user_message;
use super::{
    _scaffolding::{strip_stale_todo_snapshot, todo_snapshot_is_only_content},
    assembly::fresh_compaction_message_copy,
    context_accounting::current_image_token_cost,
    row_kinds::{is_summary_carrier, truthy},
    session::rough_tokens,
};
use crate::session_rules::turns::{
    coalesce_tool_call_id, tool_call_id_variants, tool_result_id_variants,
};
use serde_json::{json, Value};
use std::collections::HashSet;

const STEER: &str = "[OUT-OF-BAND USER MESSAGE";
const END_STEER: &str = "[/OUT-OF-BAND USER MESSAGE]";
const DELIMITER: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
const PRIOR: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const END: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const CONTINUE: &str = "Continue from the compressed conversation context above. This marker exists because no human user turn was available.";

pub fn conversation_history_after_compression(
    agent: &Value,
    messages: &[Value],
    previous: Option<&[Value]>,
) -> Option<Vec<Value>> {
    if truthy(&agent["_last_compression_attempt_recorded"]) {
        match agent["_last_compression_attempt_in_place"].as_bool() {
            Some(true) => Some(messages.to_vec()),
            Some(false) => None,
            None => previous.map(|v| v.to_vec()),
        }
    } else {
        truthy(&agent["_last_compaction_in_place"]).then(|| messages.to_vec())
    }
}

fn role(row: &Value) -> &str {
    row["role"].as_str().unwrap_or_default()
}
fn text(row: &Value) -> String {
    let content = &row["content"];
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p.is_object())
        .map(|p| {
            p["text"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| p["content"].as_str())
                .unwrap_or("")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn message_contains_busy_steer(row: &Value) -> bool {
    let t = text(row);
    t.contains(STEER) && t.contains(END_STEER)
}

pub fn extract_steer_text_from_message(row: &Value) -> Option<String> {
    crate::session_rules::turns::steer_display_text(row)
}

pub fn pruned_skill_reload_notice(compressed: &[Value]) -> String {
    let mut names: Vec<String> = Vec::new();
    for row in compressed {
        let t = text(row);
        for section in t.split("[SKILL_PRUNED:").skip(1) {
            let Some((_, tail)) = section
                .split(']')
                .next()
                .unwrap_or("")
                .split_once("reload with skill_view(name='")
            else {
                continue;
            };
            let Some((name, _)) = tail.split_once("')") else {
                continue;
            };
            if !name.is_empty() && !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
    }
    if names.is_empty() {
        return String::new();
    }
    let calls = names
        .iter()
        .take(20)
        .map(|n| format!("skill_view(name='{n}')"))
        .collect::<Vec<_>>()
        .join("; ");
    format!("[Skills pruned during compression — reload before acting on these tasks]\nThe task list above crossed the compression boundary verbatim, but the skill instructions that governed it were pruned. Before executing any preserved task that depends on these skills, reload them first: {calls}. After reloading, re-check that each pending task is still justified — findings recorded before the boundary may have invalidated it.")
}

fn uid(v: &Value) -> Option<&str> {
    v["message_uid"].as_str().filter(|s| !s.is_empty())
}
fn merge_user(target: &mut Value, anchor: &Value) {
    fn parts(content: &Value) -> Vec<Value> {
        content
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![json!({"type":"text","text":content.as_str().unwrap_or("")})])
    }
    let content = if anchor["content"].is_array() || target["content"].is_array() {
        let mut combined = parts(&anchor["content"]);
        combined.extend(parts(&target["content"]));
        Value::Array(combined)
    } else {
        json!(format!("{}\n\n{}", text(anchor), text(target)).trim())
    };
    let mut ids: Vec<String> = Vec::new();
    let mut sends: Vec<String> = Vec::new();
    for row in [anchor, &*target] {
        for id in uid(row).into_iter().chain(
            row["_absorbed_message_uids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        ) {
            if !id.is_empty() && !ids.iter().any(|x| x == id) {
                ids.push(id.to_owned());
            }
        }
        let meta = &row["display_metadata"];
        for id in meta["submission_id"].as_str().into_iter().chain(
            meta["submission_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        ) {
            if !id.is_empty() && !sends.iter().any(|x| x == id) {
                sends.push(id.to_owned());
            }
        }
    }
    if let Some(map) = target.as_object_mut() {
        for flag in [
            "_todo_snapshot_synthetic",
            "_empty_recovery_synthetic",
            "_verification_stop_synthetic",
            "_pre_verify_synthetic",
            "_dropped_toolcall_nudge",
            "_kanban_stop_synthetic",
            "api_content",
        ] {
            map.remove(flag);
        }
    }
    target["content"] = content;
    if let Some(first) = ids.first() {
        target["message_uid"] = json!(first);
    }
    if ids.len() > 1 {
        target["_absorbed_message_uids"] = json!(&ids[1..]);
    }
    if let Some(meta) = target["display_metadata"].as_object_mut() {
        meta.remove("typed_ask");
    }
    if !sends.is_empty() {
        if !target["display_metadata"].is_object() {
            target["display_metadata"] = json!({});
        }
        target["display_metadata"]["submission_id"] = json!(sends[0]);
        if sends.len() > 1 {
            target["display_metadata"]["submission_ids"] = json!(sends);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressedUserTurnOutcome {
    Inserted,
    Merged,
    AlreadyPresent,
    NothingInFlight,
    PlaceholderAppended,
}
impl CompressedUserTurnOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inserted => "inserted",
            Self::Merged => "merged",
            Self::AlreadyPresent => "already_present",
            Self::NothingInFlight => "nothing_in_flight",
            Self::PlaceholderAppended => "placeholder_appended",
        }
    }
}

fn insert_user(rows: &mut Vec<Value>, mut anchor: Value) -> CompressedUserTurnOutcome {
    anchor["_db_persisted"] = true.into();
    if let Some(index) = (0..rows.len())
        .find(|&i| role(&rows[i]) == "assistant" && (i == 0 || role(&rows[i - 1]) != "user"))
    {
        rows.insert(index, anchor);
    } else if let Some(last) = rows
        .last_mut()
        .filter(|v| role(v) == "user" && !is_summary_carrier(v))
    {
        merge_user(last, &anchor);
        last["_db_persisted"] = true.into();
        return CompressedUserTurnOutcome::Merged;
    } else {
        rows.push(anchor);
    }
    CompressedUserTurnOutcome::Inserted
}

pub fn ensure_compressed_has_user_turn(
    original: &[Value],
    rows: &mut Vec<Value>,
) -> CompressedUserTurnOutcome {
    use CompressedUserTurnOutcome::*;
    if rows.iter().any(|row| {
        is_real_user_message(row)
            || (role(row) == "tool" && message_contains_busy_steer(row))
            || (is_summary_carrier(row)
                && text(row).contains("[STILL IN PROGRESS — this is the active request"))
    }) {
        return AlreadyPresent;
    }
    for row in original.iter().rev() {
        if is_real_user_message(row) {
            return insert_user(rows, fresh_compaction_message_copy(row));
        }
        if role(row) == "tool" {
            if let Some(steer) = extract_steer_text_from_message(row) {
                return insert_user(rows, json!({"role":"user","content":steer}));
            }
        }
    }
    for row in original.iter().rev() {
        if role(row) == "user" {
            let stripped = strip_stale_todo_snapshot(&row["content"]);
            if stripped != row["content"]
                && todo_snapshot_is_only_content(&row["content"], &stripped)
            {
                continue;
            }
        }
        if role(row) != "assistant" || truthy(&row["tool_calls"]) || is_summary_carrier(row) {
            break;
        }
        if !text(row).trim().is_empty() {
            return NothingInFlight;
        }
    }
    rows.push(json!({"role":"user","content":CONTINUE}));
    PlaceholderAppended
}

pub fn messages_match_scoped_identity(a: &Value, b: &Value) -> bool {
    a.is_object()
        && b.is_object()
        && a["role"] == b["role"]
        && a["content"] == b["content"]
        && (a["timestamp"].is_null()
            || b["timestamp"].is_null()
            || a["timestamp"] == b["timestamp"])
}

pub fn stamp_scoped_twins(targets: &mut [Value], source: &Value, exact_counts_stamped: bool) {
    let mut hit = false;
    if !source["timestamp"].is_null() {
        for row in targets.iter_mut().filter(|r| {
            r["timestamp"] == source["timestamp"] && messages_match_scoped_identity(r, source)
        }) {
            hit |= exact_counts_stamped || !truthy(&row["_db_persisted"]);
            row["_db_persisted"] = true.into();
        }
    }
    if !hit {
        for row in targets
            .iter_mut()
            .filter(|r| messages_match_scoped_identity(r, source))
        {
            row["_db_persisted"] = true.into();
        }
    }
}

fn unwrapped(row: &Value) -> Option<Value> {
    if !is_summary_carrier(row) {
        return Some(row.clone());
    }
    let mut prior = None;
    if let Some(s) = row["content"].as_str() {
        let kept = if let Some((before, _)) = s.split_once(DELIMITER) {
            before
                .trim()
                .strip_prefix(PRIOR)
                .unwrap_or(before.trim())
                .trim_start()
        } else {
            s.split_once(END)
                .map_or("", |(_, after)| after.trim_start())
        };
        if !kept.is_empty() {
            prior = Some(json!(kept));
        }
    } else if let Some(parts) = row["content"].as_array() {
        for (i, part) in parts.iter().enumerate() {
            let t = part
                .as_str()
                .or_else(|| part["text"].as_str())
                .unwrap_or("");
            let (kept, mut blocks, after) = if let Some((before, _)) = t.split_once(DELIMITER) {
                (before, parts[..i].to_vec(), false)
            } else if let Some((_, tail)) = t.split_once(END) {
                (tail.trim_start(), Vec::new(), true)
            } else {
                continue;
            };
            if !kept.trim().is_empty() {
                let mut p = part.clone();
                if p.is_string() {
                    p = json!(kept)
                } else {
                    p["text"] = json!(kept)
                }
                blocks.push(p);
            }
            if after {
                blocks.extend_from_slice(&parts[i + 1..]);
            }
            if !blocks.is_empty() {
                prior = Some(Value::Array(blocks));
            }
            break;
        }
    }
    if prior.is_none() && role(row) == "assistant" && truthy(&row["tool_calls"]) {
        prior = Some(json!(""));
    }
    let mut result = row.clone();
    result["content"] = prior?;
    let map = result.as_object_mut()?;
    map.remove("_compressed_summary");
    if map.get("display_kind").and_then(Value::as_str) == Some("hidden") {
        map.remove("display_kind");
    }
    Some(result)
}

fn call_ids(row: &Value) -> HashSet<&str> {
    row["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(coalesce_tool_call_id)
        .filter(|id| !id.is_empty())
        .collect()
}
fn result_id(row: &Value) -> &str {
    let raw = row["tool_call_id"].as_str().unwrap_or("").trim();
    raw.split_once('|')
        .map(|(left, _)| left.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(raw)
}
fn reused(original: &[Value]) -> HashSet<&str> {
    let (mut seen, mut duplicates) = (HashSet::new(), HashSet::new());
    for row in original.iter().filter(|row| role(row) == "assistant") {
        for id in call_ids(row) {
            if !seen.insert(id) {
                duplicates.insert(id);
            }
        }
    }
    duplicates
}
fn ambiguous(row: &Value, duplicates: &HashSet<&str>) -> bool {
    call_ids(row).iter().any(|id| duplicates.contains(id)) || duplicates.contains(result_id(row))
}
fn same(a: &Value, b: &Value) -> bool {
    let (a_text, b_text) = (text(a), text(b));
    if a_text.trim().is_empty() && b_text.trim().is_empty() {
        a["content"] == b["content"]
    } else {
        a_text.trim() == b_text.trim()
    }
}

fn matches_row(candidate: &Value, original: &Value, duplicates: &HashSet<&str>) -> bool {
    if role(candidate) != role(original) {
        return false;
    }
    let Some(current) = unwrapped(candidate) else {
        return false;
    };
    if let (Some(a), Some(b)) = (candidate["_row_id"].as_i64(), original["_row_id"].as_i64()) {
        return a == b;
    }
    if role(original) == "tool" {
        let id = result_id(original);
        return !id.is_empty() && !duplicates.contains(id) && result_id(&current) == id;
    }
    if role(original) != "assistant" {
        return false;
    }
    let (a, b) = (call_ids(&current), call_ids(original));
    let unique = !b.iter().any(|id| duplicates.contains(id));
    if a.is_empty() != b.is_empty() || (unique && a != b) {
        return false;
    }
    if b.is_empty() || !text(original).trim().is_empty() {
        same(&current, original)
    } else {
        unique && a == b
    }
}

pub fn is_valid_reply_slice(rows: &[Value]) -> bool {
    if rows.first().is_none_or(|row| role(row) != "assistant") {
        return false;
    }
    let mut pending: Vec<HashSet<&str>> = Vec::new();
    let mut previous = "";
    for row in rows {
        match role(row) {
            "assistant" if pending.is_empty() && previous != "assistant" => {
                pending.extend(
                    row["tool_calls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(tool_call_id_variants),
                );
            }
            "tool" => {
                let ids = tool_result_id_variants(&row["tool_call_id"]);
                let Some(index) = pending.iter().position(|call| !call.is_disjoint(&ids)) else {
                    return false;
                };
                pending.remove(index);
            }
            _ => return false,
        }
        previous = role(row);
    }
    pending.is_empty()
}

fn insertion_index(
    followers: &[Value],
    rows: &[Value],
    duplicates: &HashSet<&str>,
    floor: usize,
) -> Option<usize> {
    let mut unclear = false;
    for follower in followers.iter().filter(|r| r.is_object()) {
        if ambiguous(follower, duplicates) {
            unclear |= rows[floor..].iter().any(|r| ambiguous(r, duplicates));
            continue;
        }
        let rid = follower["_row_id"].as_i64();
        let key = uid(follower);
        if rid.is_some() || key.is_some() {
            for i in (floor..rows.len()).rev() {
                let row = &rows[i];
                let matches = if rid.is_some() {
                    row["_row_id"].as_i64() == rid
                } else {
                    uid(row) == key
                };
                if role(row) == role(follower)
                    && matches
                    && (is_summary_carrier(follower) || unwrapped(row).is_some())
                {
                    return Some(i);
                }
            }
        }
        for i in (floor..rows.len()).rev() {
            let row = &rows[i];
            if role(row) != role(follower)
                || matches!((rid,row["_row_id"].as_i64()),(Some(a),Some(b)) if a != b)
            {
                continue;
            }
            let Some(candidate) = (if is_summary_carrier(follower) {
                Some(row.clone())
            } else {
                unwrapped(row)
            }) else {
                continue;
            };
            let (left, right) = (call_ids(&candidate), call_ids(follower));
            let found = if !left.is_empty() || !right.is_empty() {
                left == right
            } else if role(follower) == "tool"
                && (!result_id(&candidate).is_empty() || !result_id(follower).is_empty())
            {
                result_id(&candidate) == result_id(follower)
            } else {
                same(&candidate, follower)
            };
            if found {
                return Some(i);
            }
        }
    }
    if unclear {
        return None;
    }
    if followers.iter().any(is_real_user_message)
        && rows.len() > floor
        && rows.last().is_some_and(is_real_user_message)
    {
        return Some(rows.len() - 1);
    }
    Some(rows.len())
}

fn latest_reply_region(
    original: &[Value],
    rows: &[Value],
    start: usize,
    end: usize,
    duplicates: &HashSet<&str>,
) -> (usize, usize) {
    let followers = &original[end + 1..];
    let floor = if followers.iter().any(is_summary_carrier) {
        0
    } else {
        rows.iter()
            .rposition(|r| is_summary_carrier(r) && unwrapped(r).is_none())
            .map_or(0, |i| i + 1)
    };
    let tail = insertion_index(followers, rows, duplicates, floor);
    let mut right = tail.unwrap_or(rows.len());
    while right > floor
        && role(&rows[right - 1]) == "user"
        && !is_real_user_message(&rows[right - 1])
    {
        right -= 1;
    }
    if tail == Some(rows.len()) && right > floor && is_real_user_message(&rows[right - 1]) {
        if followers.iter().any(is_real_user_message) {
            right -= 1;
        } else if right >= floor + 2 {
            let (previous, last) = (&rows[right - 2], &original[end]);
            let prompts = &original[..start];
            let prompt = prompts
                .iter()
                .any(|r| role(r) == "user" && same(&rows[right - 1], r));
            let unique = !prompts
                .iter()
                .any(|r| role(r) == "assistant" && same(r, last));
            let exact = last["_row_id"]
                .as_i64()
                .is_some_and(|id| previous["_row_id"] == id);
            if !prompt && matches_row(previous, last, duplicates) && (exact || unique) {
                right -= 1;
            }
        }
    }
    let mut left = right;
    while left > floor
        && matches!(role(&rows[left - 1]), "assistant" | "tool")
        && unwrapped(&rows[left - 1]).is_some()
    {
        left -= 1;
    }
    (left, right)
}

/// Only restore complete tool exchanges. Matching a re-used call identifier
/// without a durable row identity cannot locate the original exchange.
pub fn ensure_compressed_keeps_last_assistant_reply(
    original: &[Value],
    compressed: &mut Vec<Value>,
) -> Option<Vec<Value>> {
    ensure_last_reply_with(original, compressed, |r| {
        rough_tokens(r, current_image_token_cost())
    })
}

pub fn ensure_last_reply_with(
    original: &[Value],
    rows: &mut Vec<Value>,
    estimate: impl Fn(&[Value]) -> usize,
) -> Option<Vec<Value>> {
    let visible = |r: &Value| role(r) == "assistant" && !text(r).trim().is_empty();
    let end = original
        .iter()
        .rposition(|r| visible(r) && !truthy(&r["tool_calls"]) && !is_summary_carrier(r))?;
    let mut start = end;
    if original[end + 1..]
        .iter()
        .filter(|r| is_real_user_message(r))
        .count()
        <= 1
    {
        for i in (0..end).rev() {
            let r = &original[i];
            if !matches!(role(r), "assistant" | "tool")
                || is_summary_carrier(r)
                || (role(r) == "assistant" && role(&original[i + 1]) == "assistant")
            {
                break;
            }
            if visible(r) {
                start = i;
            }
        }
    }
    let duplicates = reused(original);
    let (floor, right) = latest_reply_region(original, rows, start, end, &duplicates);
    let present = |i: usize| {
        rows[floor..right]
            .iter()
            .any(|r| matches_row(r, &original[i], &duplicates))
    };
    let mut missing = Vec::new();
    let mut i = start;
    while i <= end {
        if present(i) {
            i += 1;
            continue;
        }
        let first = i;
        i += 1;
        while i <= end && !present(i) {
            i += 1;
        }
        if original[first..i].iter().any(visible) {
            missing.push((first, i));
        }
    }
    if missing.is_empty() {
        return None;
    }
    let before = estimate(original);
    let mut restored = Vec::new();
    for (first, stop) in missing.into_iter().rev() {
        let Some(index) = insertion_index(&original[stop..], rows, &duplicates, floor) else {
            continue;
        };
        let unsafe_id = rows.iter().any(|r| ambiguous(r, &duplicates));
        for from in first..stop {
            let part = &original[from..stop];
            if !visible(&part[0])
                || (unsafe_id && part.iter().any(|r| ambiguous(r, &duplicates)))
                || !is_valid_reply_slice(part)
            {
                continue;
            }
            let next = rows.get(index).map(role);
            if (index > 0 && role(&rows[index - 1]) == "assistant")
                || next == Some("tool")
                || (next == Some("assistant") && part.last().map(role) == Some("assistant"))
            {
                continue;
            }
            let mut anchors: Vec<_> = part.iter().map(fresh_compaction_message_copy).collect();
            let after = estimate(rows);
            if after < before && before < after.saturating_add(estimate(&anchors)) {
                continue;
            }
            for anchor in &mut anchors {
                anchor["_db_persisted"] = true.into();
            }
            rows.splice(index..index, anchors.iter().cloned());
            restored.splice(0..0, anchors);
            break;
        }
    }
    (!restored.is_empty()).then_some(restored)
}

crate::native::inputs::fields! {
    Message {
        content,
        role,
        row_id ["_row_id"],
        tool_call_id,
        tool_calls,
    }
    Msg {
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        role,
        tool_call_id,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    OrigRow {
        role,
    }
    Source {
        timestamp,
    }
    Target {
        content,
        timestamp,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Anchor {
        content,
    }
    Candidate {
        role,
    }
    Follower {
        role,
    }
    Left {
        content,
        role,
        timestamp,
    }
    Right {
        content,
        role,
        timestamp,
    }
}

crate::native::inputs::checks! {
    Message {
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_assistant ["role"] ne => "assistant",
        role_is_not_tool ["role"] ne => "tool",
        role_is_not_user ["role"] ne => "user",
    }
    Msg {
        role_is_tool ["role"] eq => "tool",
    }
}
