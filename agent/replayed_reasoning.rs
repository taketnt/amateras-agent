//! Replay input estimates use the reported token count when available.
//! Opaque checkpoint bytes are never counted as prompt text.
use super::message_metadata::stamped_reasoning_tokens;
use serde_json::Value;

pub fn strip_opaque_replay_items(items: &Value) -> Value {
    let Some(items) = items.as_array() else {
        return items.clone();
    };
    Value::Array(
        items
            .iter()
            .map(|item| {
                let Some(fields) = item.as_object() else {
                    return item.clone();
                };
                Value::Object(
                    fields
                        .iter()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                if k == "encrypted_content" {
                                    Value::String(String::new())
                                } else {
                                    v.clone()
                                },
                            )
                        })
                        .collect(),
                )
            })
            .collect(),
    )
}
fn legacy(item: &Value) -> usize {
    let Some(data) = item["encrypted_content"].as_str() else {
        return 0;
    };
    let ratio = if item["_issuer_kind"] == "xai_responses" {
        1.6
    } else {
        13.5
    };
    (data.chars().count() as f64 / ratio) as usize
}
pub fn codex_reasoning_replay_tokens(row: &Value) -> usize {
    if row["type"] == "reasoning" {
        return legacy(row);
    }
    if row["role"] != "assistant" {
        return 0;
    }
    let count = row["codex_reasoning_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] != "compaction")
        .map(legacy)
        .fold(0usize, usize::saturating_add);
    if count == 0 {
        0
    } else {
        signed_thinking_replay_tokens(row, count)
    }
}
pub fn signed_thinking_replay_tokens(row: &Value, readable: usize) -> usize {
    match stamped_reasoning_tokens(row) {
        0 => readable,
        n => n,
    }
}

crate::native::inputs::fields! {
    Msg {
        codex_reasoning_items,
        role,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        issuer_kind ["_issuer_kind"] || "",
        type_field ["type"],
    }
}

pub const DEFAULT_LEGACY_CHARS_PER_TOKEN: f64 = 13.5;

crate::native::inputs::required! {
    Item {
        encrypted_content,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Item {
        encrypted_content,
    }
}

crate::native::inputs::checks! {
    Item {
        type_is_not_compaction ["type"] ne => "compaction",
    }
    Msg {
        type_is_reasoning ["type"] eq => "reasoning",
    }
}
