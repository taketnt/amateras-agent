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
