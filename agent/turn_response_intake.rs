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
    if msg["role"] == "assistant" && (msg["content"].is_array() || msg["content"].is_object()) {
        let text = coerce_content_text(&msg["content"]);
        msg["content"] = text.into();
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
