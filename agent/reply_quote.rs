//! The quoted excerpt is model input only. Keep the stored user message unchanged.
use serde_json::{json, Value};
pub const REPLY_METADATA_KEY: &str = "reply_to";
pub fn normalize_reply_to(value: &Value) -> Option<Value> {
    let author = value["author"]
        .as_str()
        .filter(|a| matches!(*a, "user" | "assistant"))?;
    let excerpt = value["excerpt"].as_str()?.trim();
    if excerpt.is_empty() {
        return None;
    }
    let mut out = json!({"author":author,"excerpt":excerpt.chars().take(2000).collect::<String>()});
    if let Some(id) = value["message_id"].as_str().filter(|s| !s.is_empty()) {
        out["message_id"] = json!(id.chars().take(256).collect::<String>())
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
    let excerpt = reply["excerpt"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("[End reply context]", "(End reply context)")
        .replace("[Reply context]", "(Reply context)");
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
