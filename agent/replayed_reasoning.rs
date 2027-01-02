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
const LEGACY_CHARS_PER_TOKEN: [(&str, f64); 1] = [("xai_responses", 1.6)];

fn legacy_tokens<'a>(items: impl IntoIterator<Item = &'a Value>) -> usize {
    items
        .into_iter()
        .filter_map(|item| {
            let data = item["encrypted_content"]
                .as_str()
                .filter(|s| !s.is_empty())?;
            let issuer = item["_issuer_kind"].as_str().unwrap_or_default();
            let ratio = LEGACY_CHARS_PER_TOKEN
                .iter()
                .find(|(kind, _)| *kind == issuer)
                .map_or(DEFAULT_LEGACY_CHARS_PER_TOKEN, |(_, ratio)| *ratio);
            Some((data.chars().count() as f64 / ratio) as usize)
        })
        .fold(0usize, usize::saturating_add)
}
pub fn codex_reasoning_replay_tokens(row: &Value) -> usize {
    if row["type"] == "reasoning" {
        return legacy_tokens([row]);
    }
    if row["role"] != "assistant" {
        return 0;
    }
    let Some(items) = row["codex_reasoning_items"].as_array() else {
        return 0;
    };
    let count = legacy_tokens(items.iter().filter(|item| item["type"] != "compaction"));
    if count == 0 {
        return 0;
    }
    match stamped_reasoning_tokens(row) {
        0 => count,
        stamped => stamped,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replayed_ciphertext_is_priced_by_issuer() {
        let items =
            json!([{"encrypted_content": "x".repeat(27)}, "text", {"encrypted_content": ""}]);
        assert_eq!(
            strip_opaque_replay_items(&items),
            json!([{"encrypted_content": ""}, "text", {"encrypted_content": ""}])
        );
        assert_eq!(strip_opaque_replay_items(&json!("raw")), json!("raw"));
        let xai = json!({"type": "reasoning", "encrypted_content": "y".repeat(16), "_issuer_kind": "xai_responses"});
        assert_eq!(codex_reasoning_replay_tokens(&xai), 10);
        let row = json!({"role": "assistant", "codex_reasoning_items": [
            {"encrypted_content": "z".repeat(27)},
            {"type": "compaction", "encrypted_content": "c".repeat(1000)}]});
        assert_eq!(codex_reasoning_replay_tokens(&row), 2);
        assert_eq!(codex_reasoning_replay_tokens(&json!({"role": "user"})), 0);
        assert_eq!(signed_thinking_replay_tokens(&json!({}), 7), 7);
    }
}
