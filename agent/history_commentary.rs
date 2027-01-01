//! History projection. The caller supplies the owning profile's display settings and redactor.
use super::think_scrubber::strip_think_blocks;
use serde_json::{json, Value};

pub const COMMENTARY_WITHHELD: &str = "commentary_withheld";
fn fence(mut text: &str) -> String {
    let mut out = String::new();
    let open = "<memory-context>";
    let close = "</memory-context>";
    loop {
        let lower = text.to_ascii_lowercase();
        let Some((i, _)) = lower.match_indices(open).find(|(i, _)| {
            text[..*i]
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .trim()
                .is_empty()
                && text[*i + open.len()..].starts_with(['\r', '\n'])
        }) else {
            out.push_str(text);
            break;
        };
        out.push_str(&text[..i]);
        let Some(end) = lower[i..].find(close) else {
            break;
        };
        text = &text[i + end + close.len()..];
    }
    out.trim().to_owned()
}
pub fn visible_commentary(text: &str, redact: &dyn Fn(&str) -> String) -> String {
    let clean = fence(strip_think_blocks(text).trim());
    if clean.is_empty() {
        clean
    } else {
        redact(&clean)
    }
}
fn phase_message_items(message: &Value, commentary: bool) -> Vec<String> {
    let raw = &message["codex_message_items"];
    let parsed = raw
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    parsed
        .as_ref()
        .unwrap_or(raw)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            if item["type"] != "message" || item["role"] != "assistant" {
                return None;
            }
            let phase = match &item["phase"] {
                Value::String(s) => s.trim().to_ascii_lowercase(),
                Value::Null => "final".into(),
                _ => return None,
            };
            if !(if commentary {
                phase == "commentary"
            } else {
                matches!(phase.as_str(), "final" | "final_answer")
            }) {
                return None;
            }
            let text: String = item["content"]
                .as_array()?
                .iter()
                .filter(|p| p["type"] == "output_text")
                .filter_map(|p| p["text"].as_str())
                .collect();
            (!text.trim().is_empty()).then(|| text.trim().to_owned())
        })
        .collect()
}
pub fn commentary_items(m: &Value) -> Vec<String> {
    phase_message_items(m, true)
}
fn without_flattened_commentary(reasoning: &str, raw: &[String]) -> String {
    let mut remaining = reasoning.to_owned();
    let mut sorted: Vec<_> = raw.iter().collect();
    sorted.sort_by_key(|v| std::cmp::Reverse(v.chars().count()));
    for item in sorted {
        while let Some((i, _)) = remaining.match_indices(item.as_str()).find(|(i, _)| {
            let end = *i + item.len();
            (*i == 0 || remaining[..*i].ends_with('\n'))
                && (end == remaining.len() || remaining[end..].starts_with('\n'))
        }) {
            let before = &remaining[..i];
            let after = &remaining[i + item.len()..];
            let prefix = before.trim_end_matches('\n');
            let suffix = after.trim_start_matches('\n');
            let gap = if prefix.is_empty() || suffix.is_empty() {
                ""
            } else if before.ends_with("\n\n") || after.starts_with("\n\n") {
                "\n\n"
            } else {
                "\n"
            };
            remaining = format!("{prefix}{gap}{suffix}");
        }
    }
    remaining
}
fn flag(v: &Value, default: bool) -> bool {
    match v {
        Value::Null => default,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().is_some_and(|v| v != 0),
        Value::String(s) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "yes" | "on" | "true"
        ),
        _ => false,
    }
}
pub fn project_history_commentary(
    messages: &[Value],
    display: Option<&Value>,
    redact: &dyn Fn(&str) -> String,
) -> Vec<Value> {
    let enabled = display.is_some_and(|d| {
        d.is_object()
            && flag(&d["show_commentary"], true)
            && flag(&d["interim_assistant_messages"], true)
    });
    messages
        .iter()
        .map(|m| {
            let mut out = m.clone();
            if m["role"] != "assistant" || m["display_kind"] == "hidden" {
                return out;
            }
            let raw = commentary_items(m);
            if raw.is_empty() {
                return out;
            }
            out["display_commentary"] = json!([]);
            if enabled && !flag(&m["display_metadata"][COMMENTARY_WITHHELD], false) {
                out["display_commentary"] = Value::Array(
                    raw.iter()
                        .map(|v| visible_commentary(v, redact))
                        .filter(|s| !s.is_empty())
                        .map(Value::String)
                        .collect(),
                );
            }
            let reason = ["reasoning", "reasoning_content", "reasoning_details"]
                .iter()
                .map(|k| &m[*k])
                .find(|v| !v.is_null() && v.as_str() != Some(""));
            if let Some(s) = reason.unwrap_or(&Value::Null).as_str() {
                out["display_reasoning"] = Value::String(without_flattened_commentary(s, &raw));
            } else if reason.is_none() {
                out["display_reasoning"] = json!("");
            }
            if let Some(content) = m
                .get("display_content")
                .or_else(|| m.get("content"))
                .or_else(|| m.get("text"))
                .and_then(Value::as_str)
            {
                if raw.iter().any(|t| content.contains(t.as_str())) {
                    let finals = phase_message_items(m, false);
                    if finals.is_empty() || content.trim() != finals.join("\n") {
                        out["display_content"] = Value::String(visible_commentary(content, redact));
                        if raw.iter().any(|t| content.starts_with(t.as_str())) {
                            out["display_commentary"] = json!([]);
                        }
                    }
                }
            }
            out
        })
        .collect()
}

crate::native::inputs::fields! {
    Message {
        codex_message_items,
        display_kind,
        display_metadata || {},
        reasoning,
        reasoning_content,
        reasoning_details,
        role,
        text,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        content,
        phase,
        role,
        type_field ["type"],
    }
    Part {
        text,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        interim_assistant_messages,
        show_commentary,
    }
}

crate::native::inputs::required! {
    Part {
        text,
    }
}

crate::native::inputs::assign! {
    Projected {
        set_display_commentary ["display_commentary"],
        set_display_content ["display_content"],
        set_display_reasoning ["display_reasoning"],
    }
}

crate::native::inputs::checks! {
    Item {
        role_is_not_assistant ["role"] ne => "assistant",
        type_is_not_message ["type"] ne => "message",
    }
    Message {
        display_kind_is_hidden ["display_kind"] eq => "hidden",
        role_is_not_assistant ["role"] ne => "assistant",
    }
    Part {
        type_is_output_text ["type"] eq => "output_text",
    }
}
