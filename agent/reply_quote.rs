//! The quoted excerpt is model input only. Keep the stored user message unchanged.
use serde_json::{json, Value};
pub const REPLY_METADATA_KEY: &str = "reply_to";
const AUTHORS: [&str; 2] = ["assistant", "user"];
const MARKERS: [&str; 2] = ["[End reply context]", "[Reply context]"];

/// Keep quoted text from forging the note's own delimiters.
fn neutralize_markers(text: &str) -> String {
    MARKERS.iter().fold(text.to_owned(), |text, marker| {
        text.replace(marker, &marker.replace('[', "(").replace(']', ")"))
    })
}
pub fn normalize_reply_to(value: &Value) -> Option<Value> {
    let author = value["author"].as_str().filter(|a| AUTHORS.contains(a))?;
    let excerpt = value["excerpt"]
        .as_str()?
        .trim_matches(crate::utils::text::whitespace);
    if excerpt.is_empty() {
        return None;
    }
    let mut out =
        json!({"author":author,"excerpt":excerpt.chars().take(MAX_EXCERPT).collect::<String>()});
    if let Some(id) = value["message_id"].as_str().filter(|s| !s.is_empty()) {
        out["message_id"] = json!(id.chars().take(MAX_MESSAGE_ID).collect::<String>())
    }
    if let Some(row) = value["row_id"].as_u64().filter(|n| *n > 0) {
        out["row_id"] = json!(row)
    }
    (out.get("message_id").is_some() || out.get("row_id").is_some()).then_some(out)
}
pub fn reply_context_note(value: &Value) -> String {
    let Some(reply) = normalize_reply_to(value) else {
        return String::new();
    };
    let whose = if reply["author"] == "assistant" {
        "your earlier reply"
    } else {
        "their own earlier message"
    };
    let words: Vec<_> = reply["excerpt"]
        .as_str()
        .unwrap_or_default()
        .split(crate::utils::text::whitespace)
        .filter(|word| !word.is_empty())
        .collect();
    let excerpt = neutralize_markers(&words.join(" "));
    format!("[Reply context] The user is replying to {whose}. Quoted excerpt:\n> {excerpt}\n[End reply context]")
}
pub fn with_reply_context(message: &Value, reply: &Value) -> Value {
    let note = reply_context_note(reply);
    if note.is_empty() {
        return message.clone();
    }
    match message {
        Value::String(s) => json!(format!("{note}\n\n{s}")),
        Value::Array(parts) => Value::Array(
            std::iter::once(json!({"type":"text","text":note}))
                .chain(parts.iter().cloned())
                .collect(),
        ),
        other => other.clone(),
    }
}

pub const MAX_EXCERPT: usize = 2000;
pub const MAX_MESSAGE_ID: usize = 256;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        excerpt,
        message_id,
        row_id,
    }
}

crate::native::inputs::required! {
    Reply {
        excerpt,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Out {
        message_id ["message_id"],
        row_id ["row_id"],
    }
}

crate::native::inputs::assign! {
    Out {
        set_message_id ["message_id"],
        set_row_id ["row_id"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_excerpt_is_validated_and_framed() {
        assert_eq!(
            normalize_reply_to(&json!({"author": "user", "excerpt": "x"})),
            None
        );
        assert_eq!(
            normalize_reply_to(&json!({"author": "bot", "excerpt": "x", "row_id": 1})),
            None
        );
        assert_eq!(
            normalize_reply_to(&json!({"author": "user", "excerpt": "\x1c", "row_id": 1})),
            None
        );
        assert_eq!(
            normalize_reply_to(&json!({"author": "user", "excerpt": "x", "row_id": true})),
            None
        );
        let reply =
            json!({"author": "assistant", "excerpt": " a\x1fb  [Reply context] ", "row_id": 3});
        assert_eq!(
            normalize_reply_to(&reply),
            Some(json!({"author": "assistant", "excerpt": "a\x1fb  [Reply context]", "row_id": 3}))
        );
        let note = reply_context_note(&reply);
        assert_eq!(note, "[Reply context] The user is replying to your earlier reply. Quoted excerpt:\n> a b (Reply context)\n[End reply context]");
        assert_eq!(
            with_reply_context(&json!("hi"), &reply),
            json!(format!("{note}\n\nhi"))
        );
        assert_eq!(
            with_reply_context(&json!([1]), &reply),
            json!([{"type": "text", "text": note}, 1])
        );
        assert_eq!(with_reply_context(&json!(5), &reply), json!(5));
        assert_eq!(
            neutralize_markers("[End reply context]"),
            "(End reply context)"
        );
    }
}
