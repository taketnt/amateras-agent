//! Reconstruct streamed summaries without merging opaque replay blocks.
use serde_json::Value;

pub fn separate_glued_reasoning_blocks(previous: &str, delta: &str) -> String {
    if previous.ends_with(|c: char| !crate::utils::text::whitespace(c))
        && delta
            .strip_prefix("**")
            .is_some_and(|tail| tail.contains("**"))
    {
        format!("\n\n{delta}")
    } else {
        delta.to_owned()
    }
}

fn detail_key(detail: &Value) -> Option<&'static str> {
    match detail["type"].as_str()? {
        "reasoning.text" => Some("text"),
        "reasoning.summary" => Some("summary"),
        _ => None,
    }
}

pub fn streamed_reasoning_detail_text(detail: &Value) -> &str {
    detail_key(detail)
        .and_then(|k| detail[k].as_str())
        .unwrap_or_default()
}

pub fn append_streamed_reasoning_detail(details: &mut Vec<Value>, delta: &Value) {
    if !delta.is_object() {
        return;
    }
    if let (Some(last), Some(key)) = (details.last_mut(), detail_key(delta)) {
        if last["type"] == delta["type"] && delta[key].is_string() {
            if last[key].is_null() {
                last[key] = "".into();
            }
            if let Value::String(text) = &mut last[key] {
                text.push_str(streamed_reasoning_detail_text(delta));
                for k in ["signature", "id", "format", "index"] {
                    if (last[k].is_null() || last[k] == "")
                        && !(delta[k].is_null() || delta[k] == "")
                    {
                        last[k] = delta[k].clone();
                    }
                }
                return;
            }
        }
    }
    details.push(delta.clone());
}

/// Only unsigned display copies may be edited. Opaque and signed blocks
/// must reach the next model request byte-for-byte.
pub fn redact_reasoning_fields(
    message: &mut Value,
    exact: &super::redaction::exact_stream::ExactValueStreamScrubber,
) -> Result<(), &'static str> {
    let mask = |v: &mut Value| -> Result<(), &'static str> {
        if let Value::String(s) = v {
            if !s.trim().is_empty() {
                *s = super::redaction::as_read::redact_record(s, exact, &[])?;
            }
        }
        Ok(())
    };
    for key in ["reasoning", "reasoning_content"] {
        if let Some(value) = message.get_mut(key) {
            mask(value)?;
        }
    }
    if let Some(details) = message
        .get_mut("reasoning_details")
        .and_then(Value::as_array_mut)
    {
        for detail in details {
            if ["signature", "encrypted_content", "data"]
                .iter()
                .any(|k| !detail[k].is_null() && detail[k] != "")
            {
                continue;
            }
            let key = if detail["type"] == "thinking" {
                Some("thinking")
            } else {
                detail_key(detail)
            };
            if let Some(value) = key.and_then(|k| detail.get_mut(k)) {
                mask(value)?;
            }
        }
    }
    Ok(())
}

#[test]
fn summary_boundaries() {
    use serde_json::json;
    assert_eq!(separate_glued_reasoning_blocks("text", "**"), "**");
    assert_eq!(
        separate_glued_reasoning_blocks("text ", "**Title**"),
        "**Title**"
    );
    let mut parts = vec![];
    for d in [
        json!({"type":"reasoning.summary","summary":"A"}),
        json!({"type":"reasoning.summary","summary":"B","id":"part"}),
        json!({"type":"reasoning.encrypted","data":"opaque"}),
        Value::Null,
    ] {
        append_streamed_reasoning_detail(&mut parts, &d);
    }
    assert_eq!(parts.len(), 2);
    assert_eq!(
        parts[0],
        json!({"type":"reasoning.summary","summary":"AB","id":"part"})
    );
    assert!(streamed_reasoning_detail_text(&parts[1]).is_empty());
}

crate::native::inputs::fields! {
    Msg {
        reasoning_details,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Detail {
        type_field ["type"],
    }
    Last {
        type_field ["type"],
    }
}

crate::native::inputs::assign! {
    Msg {
        set_reasoning_details ["reasoning_details"],
    }
}
