//! Character offsets for merged user messages; wire lengths count Unicode scalars.
use super::user_provenance::{MERGED_TURN_PREFIX, MERGED_TURN_SPANS};
use serde_json::{json, Value};
use std::collections::HashSet;

pub fn span_texts<'a>(message: &Value, content: &'a str) -> Option<Vec<&'a str>> {
    let spans = message[MERGED_TURN_SPANS].as_array()?;
    if spans.is_empty() {
        return None;
    }
    let mut rest = content;
    let mut texts = Vec::with_capacity(spans.len());
    for (i, span) in spans.iter().enumerate() {
        if span.as_array()?.len() != 2 || !(span[0].is_null() || span[0].is_string()) {
            return None;
        }
        if i > 0 {
            rest = rest.strip_prefix("\n\n")?
        }
        let n = usize::try_from(span[1].as_u64()?).ok()?;
        if n > rest.len() {
            return None;
        }
        let bytes = if n == 0 {
            0
        } else {
            let (i, c) = rest.char_indices().nth(n - 1)?;
            i + c.len_utf8()
        };
        texts.push(&rest[..bytes]);
        rest = &rest[bytes..];
    }
    rest.is_empty().then_some(texts)
}

pub fn constituents(message: &Value, content: &str) -> Value {
    if span_texts(message, content).is_some() {
        return message[MERGED_TURN_SPANS].clone();
    }
    let opaque = message.get(MERGED_TURN_PREFIX).is_some()
        || message["_absorbed_message_uids"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str().is_some_and(|s| !s.is_empty())));
    let uid = message["message_uid"]
        .as_str()
        .filter(|s| !opaque && !s.is_empty());
    json!([[uid, content.chars().count()]])
}

pub fn holds_only_durable_turns(message: &Value) -> bool {
    let Some(width) = message["_merged_durable_rows"].as_u64().filter(|&n| n >= 2) else {
        return false;
    };
    let Some(text) = message["content"].as_str() else {
        return false;
    };
    let Some(parts) = span_texts(message, text) else {
        return false;
    };
    let mut ids = HashSet::new();
    parts.len() as u64 == width
        && message[MERGED_TURN_SPANS]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| {
                s[0].as_str()
                    .is_some_and(|uid| !uid.is_empty() && ids.insert(uid))
            })
}

pub fn splice_turn_constituent(
    message: &Value,
    content: &str,
    replacement: &str,
    turn_uid: &str,
) -> Option<(String, Value)> {
    if turn_uid.is_empty() {
        return None;
    }
    let mut texts = span_texts(message, content)?;
    let spans = message[MERGED_TURN_SPANS].as_array()?;
    let mut hits = spans.iter().enumerate().filter(|(_, s)| s[0] == turn_uid);
    texts[hits.next()?.0] = replacement;
    if hits.next().is_some() {
        return None;
    }
    let mut kept = Vec::new();
    let mut layout = Vec::new();
    for (span, text) in spans.iter().zip(texts) {
        if !text.is_empty() {
            kept.push(text);
            layout.push(json!([span[0], text.chars().count()]));
        }
    }
    Some((kept.join("\n\n"), Value::Array(layout)))
}

fn edited_layout(message: &Value, new: &str) -> Option<Value> {
    let old = message["content"].as_str()?;
    let texts = span_texts(message, old)?;
    let (before, after) = (old.chars().count(), new.chars().count());
    let lo = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let tail = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take(before.min(after) - lo)
        .take_while(|(a, b)| a == b)
        .count();
    let mut spans = message[MERGED_TURN_SPANS].clone();
    let mut start = 0;
    for (i, text) in texts.into_iter().enumerate() {
        let width = text.chars().count();
        if start <= lo && before - tail <= start + width {
            spans[i][1] = (width + after - before).into();
            return Some(spans);
        }
        start += width + 2;
    }
    None
}

pub fn rewrite_user_content(message: &mut Value, content: Value) {
    let layout = content.as_str().and_then(|new| edited_layout(message, new));
    let Some(row) = message.as_object_mut() else {
        return;
    };
    row.remove(MERGED_TURN_SPANS);
    if let Some(spans) = layout {
        row.insert(MERGED_TURN_SPANS.into(), spans);
    }
    row.remove("api_content");
    row.remove("codex_message_items");
    use super::replay_blocks::{resync_ordered_sidecar, Sidecar};
    let flattened;
    let text = match &content {
        Value::String(s) => Some(s.as_str()),
        Value::Array(parts)
            if !parts.iter().any(|p| {
                matches!(
                    p["type"]
                        .as_str()
                        .unwrap_or_default()
                        .trim_matches(crate::utils::text::whitespace)
                        .to_ascii_lowercase()
                        .as_str(),
                    "image" | "image_url" | "input_image" | "audio" | "input_audio"
                )
            }) =>
        {
            flattened = parts
                .iter()
                .filter_map(|p| {
                    p.as_str().or_else(|| {
                        [
                            "text",
                            "content",
                            "input_text",
                            "output_text",
                            "summary_text",
                        ]
                        .iter()
                        .find_map(|key| p[*key].as_str())
                    })
                })
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            Some(flattened.as_str())
        }
        _ => None,
    };
    for (key, spec) in [
        ("anthropic_content_blocks", Sidecar::Anthropic),
        ("bedrock_content_blocks", Sidecar::Bedrock),
    ] {
        if let Some(blocks) = row.get(key).and_then(Value::as_array) {
            if let Some(text) = text {
                let synced = resync_ordered_sidecar(blocks, text, spec);
                row.insert(key.into(), Value::Array(synced));
            } else {
                row.remove(key);
            }
        }
    }
    row.insert("content".into(), content);
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn durable_layout() {
        let mut row = json!({"content":"日\n\n本","_merged_turn_spans":[["a",1],["b",1]],"_merged_durable_rows":2,"anthropic_content_blocks":[]});
        assert!(holds_only_durable_turns(&row));
        row[MERGED_TURN_SPANS][1][0] = json!("a");
        assert!(!holds_only_durable_turns(&row));
        rewrite_user_content(&mut row, json!([{"type":"\u{1c}image"}]));
        assert!(row.get("anthropic_content_blocks").is_none());
        assert_eq!(
            constituents(&json!({"message_uid":"a","_merged_turn_prefix":null}), "日"),
            json!([[null, 1]])
        );
    }
}
