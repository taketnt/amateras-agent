use serde_json::Value;

pub fn is_non_visible_part(part: &Value) -> bool {
    let kind = part["type"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(
        kind.as_str(),
        "thinking" | "reasoning" | "redacted_thinking" | "summary_text" | "reasoning_summary"
    ) || kind.starts_with("reasoning.")
}
pub fn coerce_content_text(raw: &Value) -> String {
    match raw {
        Value::Array(parts) => parts
            .iter()
            .filter(|p| !is_non_visible_part(p))
            .filter_map(|p| {
                if let Some(s) = p.as_str() {
                    return Some(s.to_owned());
                }
                let text = p.get("text")?;
                if p["type"] == "text" {
                    text.as_str().map(str::to_owned)
                } else {
                    Some(
                        text.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| text.to_string()),
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(_) if is_non_visible_part(raw) => String::new(),
        Value::Object(_) => ["text", "content"]
            .into_iter()
            .filter_map(|k| raw[k].as_str())
            .find(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| raw.to_string()),
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
/// Preserve tool objects and the native response metadata. Only normalize visible text.
pub fn normalize_model_response(mut msg: Value) -> Value {
    use super::reasoning_carriers::{
        field, has_signed_content, is_google_thought_delta, replay_message_parts,
        typed_block_reasoning,
    };
    if msg["role"] != "assistant" {
        return msg;
    }
    let thought = is_google_thought_delta(&msg);
    if thought || has_signed_content(&msg["content"]) {
        msg["reasoning_promotion_veto"] = true.into();
    }
    if thought {
        if msg["content"].is_object() {
            msg["content"] = super::reasoning_carriers::flatten(&msg["content"]).into();
        }
        replay_message_parts(&mut msg);
    }
    if msg["content"].is_array() || msg["content"].is_object() {
        if ["reasoning", "reasoning_content"]
            .iter()
            .all(|k| !crate::native::json_truthy(field(&msg, k)))
        {
            let typed = typed_block_reasoning(&msg["content"], false);
            if !typed.is_empty() {
                msg["reasoning"] = typed.into();
            }
        }
        msg["content"] = coerce_content_text(&msg["content"]).into();
    }
    msg
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        content => "",
        text => "",
    }
}

crate::native::inputs::required! {
    Part {
        text,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Part {
        text ["text"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    InterimMsg {
        reasoning_or_codex_reasoning_items ["reasoning", "codex_reasoning_items"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    InterimMsg {
        codex_reasoning_items,
        reasoning,
    }
}

crate::native::inputs::checks! {
    Part {
        type_is_text ["type"] eq => "text",
    }
}

crate::native::inputs::normalized! {
    InterimMsg {
        content_strip ["content"] trim false true => "",
    }
    Part {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}

/// Expiry ends this turn. Keep only already produced display text and
/// replayable reasoning. Tool calls may be incomplete and have no receipts.
pub const DEADLINE_NOTICE: &str =
    "推論の期限に達したため、このターンを終了しました。新しいメッセージで続けられます。";
pub(super) fn expired_partial(message: &Value) -> Result<Option<Value>, String> {
    use super::{
        think_scrubber::strip_think_blocks, turn_response_check::REASONING_DEADLINE_EXCEEDED,
    };
    use serde_json::json;
    if message["role"] != "assistant"
        || message["refusal"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        || !message["error"].is_null()
    {
        return Err("unusable expired response".into());
    }
    let text = strip_think_blocks(message["content"].as_str().unwrap_or_default());
    let text = text.trim();
    let mut part =
        json!({"role":"assistant","content":text,"finish_reason":REASONING_DEADLINE_EXCEEDED});
    let mut keep = !text.is_empty();
    for key in ["reasoning", "reasoning_content"] {
        if message[key].as_str().is_some_and(|s| !s.trim().is_empty()) {
            part[key] = message[key].clone();
            keep = true;
        }
    }
    for key in ["reasoning_details", "codex_reasoning_items"] {
        let values = message
            .get(key)
            .filter(|v| v.is_array())
            .unwrap_or(&message["provider_data"][key]);
        let items = values
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| {
                v.is_object()
                    && match key {
                        "codex_reasoning_items" => v["type"] == "reasoning",
                        _ => matches!(
                            v["type"].as_str(),
                            Some(
                                "reasoning.text"
                                    | "reasoning.summary"
                                    | "reasoning.encrypted"
                                    | "thinking"
                            )
                        ),
                    }
            })
            .collect::<Vec<_>>();
        if !items.is_empty() {
            part[key] = json!(items);
            keep = true;
        }
    }
    if !keep {
        return Ok(None);
    }
    let scrub = super::redaction::exact_stream::ExactValueStreamScrubber::new(&[], &[])?;
    super::reasoning_summaries::redact_reasoning_fields(&mut part, &scrub)?;
    Ok(Some(part))
}
