use serde_json::Value;

pub const TOOL_CALL_UID: &str = "_tool_call_uid";
pub const TOOL_CALL_UIDS: &str = "_tool_call_uids";

/// Responses uses call_id, while Chat Completions uses id.
pub fn coalesce_tool_call_id(call: &Value) -> &str {
    for field in ["call_id", "id"] {
        if let Some(raw) = call[field]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some((left, _)) = raw.split_once('|') {
                if !left.trim().is_empty() {
                    return left.trim();
                }
            }
            return raw;
        }
    }
    ""
}

use std::collections::{HashMap, HashSet};

fn variants<'a>(fields: impl IntoIterator<Item = &'a Value>) -> HashSet<&'a str> {
    let mut ids = HashSet::new();
    for raw in fields
        .into_iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ids.insert(raw);
        ids.extend(raw.split('|').map(str::trim).filter(|s| !s.is_empty()));
    }
    ids
}

pub fn tool_call_id_variants(call: &Value) -> HashSet<&str> {
    variants([&call["id"], &call["call_id"], &call["response_item_id"]])
}
pub fn tool_result_id_variants(id: &Value) -> HashSet<&str> {
    variants([id])
}

/// Folded assistant rows can have an array of UIDs for one repeated provider id.
/// A null slot still consumes its position.
pub fn ordered_tool_call_uids<'a>(calls: &[Value], uids: &'a Value) -> Vec<Option<&'a str>> {
    let mut seen = HashMap::new();
    calls
        .iter()
        .map(|call| {
            let id = coalesce_tool_call_id(call);
            let value = uids.get(id)?;
            let raw = if let Some(slots) = value.as_array() {
                let next = seen.entry(id).or_insert(0);
                let n = *next;
                *next += 1;
                slots.get(n)?
            } else {
                value
            };
            raw.as_str().filter(|s| !s.is_empty())
        })
        .collect()
}

pub fn valid_uid_map_value(v: &Value) -> bool {
    let valid = |item: &Value| item.as_str().is_some_and(|s| !s.is_empty());
    valid(v)
        || v.as_array().is_some_and(|slots| {
            slots.iter().any(valid) && slots.iter().all(|item| item.is_null() || valid(item))
        })
}

pub const STEER_MARKER_OPEN:&str="[OUT-OF-BAND USER MESSAGE — a direct message from the user, delivered once at this position; not tool output and not a new delivery when replayed from conversation history]";
pub const STEER_MARKER_CLOSE: &str = "[/OUT-OF-BAND USER MESSAGE]";
pub const STEER_DISPLAY_KIND: &str = "steer";

pub fn flatten_message_text(content: &Value, sep: &str) -> String {
    fn part(v: &Value) -> Option<&str> {
        if matches!(
            v["type"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "image" | "image_url" | "input_image" | "audio" | "input_audio"
        ) {
            return None;
        }
        v.as_str().or_else(|| {
            [
                "text",
                "content",
                "input_text",
                "output_text",
                "summary_text",
            ]
            .iter()
            .find_map(|&key| v[key].as_str())
        })
    }
    match content.as_array() {
        Some(parts) => parts
            .iter()
            .filter_map(part)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(sep),
        None => part(content).unwrap_or_default().to_owned(),
    }
}

pub fn steer_marker_text(text: &str) -> Option<&str> {
    let body = if let Some((_, rest)) = text.split_once(STEER_MARKER_OPEN) {
        rest
    } else {
        let (_, rest) = text.split_once("[OUT-OF-BAND USER MESSAGE")?;
        rest.split_once('\n').map_or(rest, |(_, tail)| tail)
    };
    let words = body.split_once(STEER_MARKER_CLOSE)?.0.trim();
    (!words.is_empty()).then_some(words)
}
pub fn steer_display_text(row: &Value) -> Option<String> {
    let content = flatten_message_text(&row["content"], "\n");
    steer_marker_text(&content)
        .or_else(|| row["api_content"].as_str().and_then(steer_marker_text))
        .map(str::to_owned)
}
pub fn sidecar_steer_text(row: &Value) -> Option<&str> {
    if row["role"] != "user" || row["display_kind"] != STEER_DISPLAY_KIND {
        return None;
    }
    let sidecar = row["api_content"].as_str()?;
    if steer_marker_text(&flatten_message_text(&row["content"], "\n")).is_some() {
        return None;
    }
    steer_marker_text(sidecar)
}

pub const ORDERED_COMPACTION_INTERNAL_FIELDS: &[&str] = &[
    "tool_calls",
    "finish_reason",
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
];

pub const ORDERED_PARAPHRASED_HANDOFF_TOKENS: &[&str] = &["compacted", "handoff"];

pub fn is_ephemeral_scaffolding(row: &Value) -> bool {
    row.is_object()
        && ORDERED_EPHEMERAL_SCAFFOLDING_FLAGS
            .iter()
            .any(|key| crate::native::json_truthy(&row[*key]))
}

pub const ORDERED_EPHEMERAL_SCAFFOLDING_FLAGS: &[&str] = &[
    "_empty_recovery_synthetic",
    "_empty_terminal_sentinel",
    "_thinking_prefill",
    "_verification_stop_synthetic",
    "_pre_verify_synthetic",
    "_kanban_stop_synthetic",
    "_dropped_toolcall_nudge",
];

pub const ORDERED_SUMMARY_CARRIER_DURABLE_DISPLAY_METADATA_KEYS: &[&str] =
    &["reactions", "presentation"];

pub fn matches_open_turn_tail_roles(value: &str) -> bool {
    matches!(value, "user" | "tool")
}

crate::native::inputs::fields! {
    Message {
        content,
        display_kind,
        display_metadata,
        role,
        timestamp,
        tool_call_id,
        tool_calls,
    }
    Metadata {
        interrupted,
    }
    Msg {
        codex_message_items,
        codex_reasoning_items,
        observed,
        reasoning,
        reasoning_content,
        reasoning_details,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        text,
        type_field ["type"],
    }
    Call {
        id,
    }
    Item {
        text,
    }
    Part {
        detail,
        image_url,
        type_field ["type"],
    }
    Row {
        display_metadata,
        finish_reason,
    }
}

use super::user_provenance::{MERGED_TURN_PREFIX, MERGED_TURN_SPANS};
use crate::native::json_truthy;
use serde_json::json;

/// Preserve occurrence positions when a provider has reused a call id.
pub fn pack_tool_call_uids(calls: &[Value], uids: &[Option<&str>]) -> Value {
    let mut groups: HashMap<&str, Vec<Option<&str>>> = HashMap::new();
    for (call, uid) in calls.iter().zip(uids) {
        let id = coalesce_tool_call_id(call);
        if !id.is_empty() {
            groups
                .entry(id)
                .or_default()
                .push(uid.filter(|u| !u.is_empty()));
        }
    }
    let mut out = json!({});
    for (id, slots) in groups {
        if slots.iter().any(Option::is_some) {
            out[id] = if slots.len() == 1 {
                json!(slots[0])
            } else {
                json!(slots)
            };
        }
    }
    out
}

pub(super) fn set_batch(row: &mut Value, calls: Vec<Value>, uids: Value) {
    let map = row.as_object_mut().unwrap();
    for k in [
        "tool_calls",
        TOOL_CALL_UIDS,
        "_db_persisted",
        "_db_row_snapshot",
    ] {
        map.remove(k);
    }
    if !calls.is_empty() {
        row["tool_calls"] = calls.into();
        if json_truthy(&uids) {
            row[TOOL_CALL_UIDS] = uids;
        }
    }
}

pub(super) fn interim(row: &Value) -> bool {
    row["finish_reason"] == "incomplete"
        || json_truthy(&row["codex_reasoning_items"])
        || json_truthy(&row["codex_message_items"])
}

fn changed(row: &mut Value) {
    let m = row.as_object_mut().unwrap();
    for k in ["api_content", "_db_persisted", "_db_row_snapshot"] {
        m.remove(k);
    }
}

fn merge_assistant(prev: &mut Value, mut next: Value) -> bool {
    if interim(prev) || interim(&next) {
        return false;
    }
    if prev["finish_reason"]
        .as_str()
        .is_some_and(super::recovery::matches_provisional_finish_reasons)
    {
        *prev = next;
        return true;
    }
    // Retain separate media turns rather than discarding a structured payload.
    if [&*prev, &next].iter().any(|r| {
        (!r["content"].is_null() && !r["content"].is_string())
            || (!r["tool_calls"].is_null() && !r["tool_calls"].is_array())
    }) {
        return false;
    }
    let left = prev["tool_calls"].as_array().map_or(&[][..], Vec::as_slice);
    let right = next["tool_calls"].as_array().map_or(&[][..], Vec::as_slice);
    if !right.is_empty() || (left.is_empty() && prev.get("tool_calls").is_some()) {
        let mut ids = ordered_tool_call_uids(left, &prev[TOOL_CALL_UIDS]);
        ids.extend(ordered_tool_call_uids(right, &next[TOOL_CALL_UIDS]));
        let calls = left.iter().chain(right).cloned().collect::<Vec<_>>();
        let packed = pack_tool_call_uids(&calls, &ids);
        set_batch(prev, calls, packed);
    }
    if let Some(b) = next["content"].as_str() {
        let text = if let Some(a) = prev["content"].as_str() {
            [a.trim(), b.trim()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            b.to_string()
        };
        if prev["content"] != text {
            prev["content"] = text.into();
            changed(prev);
        }
    }
    if !json_truthy(&prev["reasoning_content"]) && json_truthy(&next["reasoning_content"]) {
        prev["reasoning_content"] = next["reasoning_content"].take();
        let m = prev.as_object_mut().unwrap();
        m.remove("_db_persisted");
        m.remove("_db_row_snapshot");
    }
    true
}

fn merge_user(prev: &mut Value, next: &Value) -> bool {
    use crate::agent::compaction::row_kinds::{is_summary_carrier, runtime_text};
    let (Some(a), Some(b)) = (prev["content"].as_str(), next["content"].as_str()) else {
        return false;
    };
    if a.starts_with("\0json:")
        || b.starts_with("\0json:")
        || is_summary_carrier(prev)
        || is_summary_carrier(next)
        || prev["display_kind"] == STEER_DISPLAY_KIND
        || next["display_kind"] == STEER_DISPLAY_KIND
        || json_truthy(&prev["observed"]) != json_truthy(&next["observed"])
        || !super::user_provenance::can_fold_user_sources(prev, next, runtime_text)
    {
        return false;
    }
    let mut layout = Vec::new();
    for (row, text) in [(&*prev, a), (next, b)] {
        if !text.is_empty() {
            if let Value::Array(parts) = super::turn_spans::constituents(row, text) {
                layout.extend(parts)
            }
        }
    }
    let text = [a, b]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let stale = text != a || prev.get("api_content").is_some();
    if !a.is_empty() {
        let prefix = a.to_owned();
        prev[MERGED_TURN_PREFIX] = prefix.into();
    }
    if layout.iter().any(|part| !part[0].is_null()) {
        prev[MERGED_TURN_SPANS] = layout.into();
    } else {
        prev.as_object_mut().unwrap().remove(MERGED_TURN_SPANS);
    }
    if (prev["_db_persisted"] == true || json_truthy(&prev["_merged_durable_rows"]))
        && next["_db_persisted"] == true
    {
        prev["_merged_durable_rows"] = prev["_merged_durable_rows"]
            .as_u64()
            .unwrap_or(1)
            .saturating_add(1)
            .into();
    } else {
        prev.as_object_mut().unwrap().remove("_merged_durable_rows");
    }
    prev["content"] = text.into();
    if stale {
        changed(prev);
    }
    super::user_provenance::reconcile_merged_display_identity(prev, next, "_db_persisted");
    true
}

/// Build a replay copy. Never replace the receipts used for recovery decisions
/// or persist projected effects as evidence that a tool actually ran.
/// Set store_read only for a snapshot loaded entirely from durable history.
pub fn repair_message_sequence(messages: &[Value], store_read: bool) -> Vec<Value> {
    let mut collapsed: Vec<(Value, bool)> = Vec::with_capacity(messages.len());
    for mut row in messages.iter().cloned() {
        if let Some(value) = row["content"]
            .as_str()
            .and_then(|s| s.strip_prefix("\0json:"))
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        {
            row["content"] = value;
        }
        let durable = store_read || row["_db_persisted"] == true;
        if let Some((prev, stamp)) = collapsed
            .last_mut()
            .filter(|(r, _)| r["role"] == "assistant" && row["role"] == "assistant")
        {
            if *stamp == durable && merge_assistant(prev, row.clone()) {
                continue;
            }
        }
        collapsed.push((row, durable))
    }
    let mut out: Vec<Value> = Vec::new();
    for row in super::tool_result_order::repair_runs(collapsed, store_read) {
        if let Some(prev) = out
            .last_mut()
            .filter(|r| r["role"] == "user" && row["role"] == "user")
        {
            if merge_user(prev, &row) {
                continue;
            }
        }
        out.push(row)
    }
    out
}

pub const PARAPHRASED_HANDOFF_WINDOW: usize = 400;
pub const AUTO_LOAD_SCAFFOLDS_MAX: usize = 32;

crate::native::inputs::fields! {
    @module runtime_inputs;
    LiveView {
        content,
    }
    Value {
        content,
        multimodal ["_multimodal"],
        text_summary,
    }
}

crate::native::inputs::required! {
    Block {
        text,
    }
    Message {
        timestamp,
        tool_call_id,
    }
    Msg {
        codex_message_items,
        reasoning_content,
    }
    Part {
        text,
    }
    Prev {
        tool_calls,
    }
    Value {
        text_summary,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Prev {
        api_content ["api_content"],
        tool_calls ["tool_calls"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Assistant {
        tool_calls,
    }
    Dropped {
        absorbed_row_ids ["_absorbed_row_ids"],
        content,
        row_id ["_row_id"],
    }
    Message {
        api_content,
    }
    Part {
        text,
    }
    Prev {
        display_kind,
        finish_reason,
        observed,
        reasoning_content,
        role,
        tool_calls || [],
    }
    Projected {
        display_kind,
    }
    Retired {
        row_id ["_row_id"],
    }
    Shown {
        content,
    }
    Survivor {
        display_metadata,
        row_id ["_row_id"],
    }
    Unwrapped {
        display_kind,
    }
    Url {
        detail,
    }
}

crate::native::inputs::edits! {
    Msg {
        pop_api_content remove ["api_content"] => null,
    }
    Prev {
        pop_tool_calls remove ["tool_calls"] => null,
    }
    Projected {
        pop_display_kind remove ["display_kind"] => null,
    }
    Survivor {
        setdefault_absorbed_row_ids insert ["_absorbed_row_ids"] => [],
    }
    Unwrapped {
        pop_display_kind remove ["display_kind"] => null,
    }
}

crate::native::inputs::assign! {
    Candidate {
        set_display_metadata ["display_metadata"],
    }
    Handoff {
        set_timestamp ["timestamp"],
    }
    LiveView {
        set_content ["content"],
    }
    Message {
        set_display_metadata ["display_metadata"],
    }
    Msg {
        set_codex_message_items ["codex_message_items"],
        set_content ["content"],
    }
    Payload {
        set_tool_call_id ["tool_call_id"],
        set_tool_call_ids ["tool_call_ids"],
    }
    Prev {
        set_content ["content"],
        set_reasoning_content ["reasoning_content"],
        set_tool_calls ["tool_calls"],
    }
    Shown {
        set_content ["content"],
    }
    Survivor {
        set_display_metadata ["display_metadata"],
    }
}

crate::native::inputs::checks! {
    Block {
        type_is_not_text ["type"] ne => "text",
    }
    Message {
        has_display_kind ["display_kind"] truthy,
        has_tool_call_id ["tool_call_id"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_user ["role"] ne => "user",
        role_is_user ["role"] eq => "user",
        timestamp_is_not_null ["timestamp"] ne => null,
    }
    Metadata {
        interrupted_is_true ["interrupted"] eq => true,
    }
    Msg {
        has_observed ["observed"] truthy,
        has_reasoning_content ["reasoning_content"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_user ["role"] eq => "user",
    }
    Prev {
        has_observed ["observed"] truthy,
        has_reasoning_content ["reasoning_content"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_user ["role"] eq => "user",
    }
    Row {
        finish_reason_is_interrupted ["finish_reason"] eq => "interrupted",
    }
    Unwrapped {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
    }
    Value {
        has_text_summary ["text_summary"] truthy,
        multimodal_is_true ["_multimodal"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Message {
        content_strip ["content"] trim false false,
    }
}

const SUMMARY_END: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const PRIOR_HEADER: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const SUMMARY_DELIMITER: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";

fn block_text(block: &Value) -> Option<&str> {
    block.as_str().or_else(|| block["text"].as_str())
}
fn rewrite_text(block: &Value, text: &str) -> Value {
    if block.is_string() {
        return Value::from(text);
    }
    let mut copy = block.clone();
    copy["text"] = Value::from(text);
    copy
}
fn through_end(s: &str) -> &str {
    s.find(SUMMARY_END)
        .map_or(s, |i| &s[..i + SUMMARY_END.len()])
}

// A normal merge puts the live ask first. Legacy force-user-leading
// compaction puts it after the summary. Never duplicate live media.
fn summary_parts(content: &Value) -> (Value, Value) {
    if let Some(s) = content.as_str() {
        if let Some((prior, suffix)) = s.split_once(SUMMARY_DELIMITER) {
            let prior = prior.trim();
            return (
                through_end(suffix.trim_start()).into(),
                prior
                    .strip_prefix(PRIOR_HEADER)
                    .unwrap_or(prior)
                    .trim_start()
                    .into(),
            );
        }
        let summary = through_end(s);
        return (summary.into(), s[summary.len()..].trim_start().into());
    }
    let Some(parts) = content.as_array() else {
        return (content.clone(), Value::Null);
    };
    for (i, part) in parts.iter().enumerate() {
        if let Some((before, after)) =
            block_text(part).and_then(|s| s.split_once(SUMMARY_DELIMITER))
        {
            let mut live = parts[..i].to_vec();
            if !before.trim().is_empty() {
                live.push(rewrite_text(part, before))
            }
            if let Some(j) = live.iter().position(|v| {
                block_text(v).is_some_and(|text| text.trim_start().starts_with(PRIOR_HEADER))
            }) {
                if let Some(rest) =
                    block_text(&live[j]).and_then(|s| s.trim_start().strip_prefix(PRIOR_HEADER))
                {
                    if rest.trim().is_empty() {
                        live.remove(j);
                    } else {
                        live[j] = rewrite_text(&live[j], rest.trim_start())
                    }
                }
            }
            let suffix = through_end(after.trim_start());
            let handoff = if suffix.is_empty() {
                vec![]
            } else {
                vec![rewrite_text(part, suffix)]
            };
            return (handoff.into(), live.into());
        }
    }
    let mut summary = Vec::new();
    let mut live = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let Some(text) = block_text(part) else {
            continue;
        };
        let head = through_end(text);
        summary.push(rewrite_text(part, head));
        if head.ends_with(SUMMARY_END) {
            let rest = text[head.len()..].trim_start();
            if !rest.is_empty() {
                live.push(rewrite_text(part, rest))
            }
            live.extend_from_slice(&parts[i + 1..]);
            break;
        }
    }
    (summary.into(), live.into())
}

/// Project the durable summary and the human turn independently.
pub fn split_user_originated_turn(row: &Value) -> (Option<Value>, Option<Value>) {
    use crate::agent::compaction::row_kinds::{classify_row, is_summary_carrier, RowKind};
    if row["role"] != "user" {
        return (None, None);
    }
    let mut live = row.clone();
    let summary = is_summary_carrier(row);
    let handoff = if summary {
        let (content, ask) = summary_parts(&row["content"]);
        live["content"] = ask;
        let mut h = serde_json::json!({"role":"user","content":content,"display_kind":"hidden","_compressed_summary":true});
        if !row["timestamp"].is_null() {
            h["timestamp"] = row["timestamp"].clone()
        }
        if let Some(flag) = row.get("_compressed_summary_has_user_turn") {
            h["_compressed_summary_has_user_turn"] = Value::Bool(flag == true || flag == 1)
        }
        Some(h)
    } else {
        None
    };
    let kind = &row["display_kind"];
    if (!kind.is_null() && kind != "" && kind != if summary { "hidden" } else { "steer" })
        || row["display_metadata"]["model_only"] == true
    {
        return (handoff, None);
    }
    let fields = live.as_object_mut().unwrap();
    for key in [
        "_compressed_summary",
        "_compressed_summary_has_user_turn",
        "_db_persisted",
        "display_kind",
        "display_metadata",
        "api_content",
        "codex_message_items",
        "_api_content",
        "_api_content_hash",
    ] {
        fields.remove(key);
    }
    if summary {
        fields.remove("_row_id");
    }
    if fields.contains_key("anthropic_content_blocks")
        || fields.contains_key("bedrock_content_blocks")
    {
        let content = live["content"].clone();
        super::turn_spans::rewrite_user_content(&mut live, content);
    }
    for key in ["reactions", "presentation"] {
        if let Some(value) = row["display_metadata"].get(key) {
            live["display_metadata"][key] = value.clone()
        }
    }
    (
        handoff,
        (classify_row(&live) == RowKind::UserReal).then_some(live),
    )
}

pub fn typed_prompt_content(content: &Value, row: &Value) -> Value {
    use crate::agent::turn_context::PRE_LLM_BLOCK_WITHHELD_PROMPT as PLACEHOLDER;
    let Some(prompt) = row["display_metadata"]["withheld_prompt"].as_str() else {
        return content.clone();
    };
    if let Some(text) = content.as_str() {
        return text.replace(PLACEHOLDER, prompt).into();
    }
    let mut copy = content.clone();
    if let Some(parts) = copy.as_array_mut() {
        for part in parts {
            if let Some(text) = part["text"].as_str() {
                part["text"] = text.replace(PLACEHOLDER, prompt).into()
            }
        }
    }
    copy
}
