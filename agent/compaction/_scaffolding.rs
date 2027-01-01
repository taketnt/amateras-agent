use crate::session_rules::{
    timestamps::strip_leading_timestamp_prefixes,
    user_provenance::{classify_user_row_provenance, MERGED_TURN_PREFIX},
};
use serde_json::Value;

pub const TODO_HEADER: &str = "[Your active task list was preserved across context compression]";
pub const TODO_FOOTER: &str = "[End of preserved task list]";
const FLAGS: [&str; 6] = [
    "_todo_snapshot_synthetic",
    "_empty_recovery_synthetic",
    "_verification_stop_synthetic",
    "_pre_verify_synthetic",
    "_dropped_toolcall_nudge",
    "_kanban_stop_synthetic",
];

pub fn has_scaffolding_flag(msg: &Value) -> bool {
    FLAGS.iter().any(|&key| match &msg[key] {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    })
}

fn synthetic(text: &str) -> bool {
    let s = strip_leading_timestamp_prefixes(text.trim_start()).trim();
    [
        "[System: Your previous response was truncated",
        "[System: The previous response was cut off",
        "[System: Your previous tool call",
        "[IMPORTANT: Background process ",
        "[IMPORTANT: Shell hook wake.",
    ]
    .iter()
    .any(|p| s.starts_with(p))
        || s.lines().next() == Some(TODO_HEADER)
}

pub fn is_user_role_scaffolding(msg: &Value) -> bool {
    let v = classify_user_row_provenance(
        msg,
        |m| m["_compressed_summary"] == true,
        |content| {
            if let Some(s) = content.as_str() {
                return s.into();
            }
            content
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p.is_object())
                .map(|p| {
                    p["text"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| p["content"].as_str())
                        .unwrap_or("")
                })
                .collect::<Vec<_>>()
                .join("\n")
        },
        synthetic,
    );
    if v.is_synthetic && !v.is_summary {
        return true;
    }
    !v.has_merged_human
        && !v.explicit_user
        && (has_scaffolding_flag(msg) || synthetic(&v.human_text))
}

pub fn close_todo_snapshot(text: &str) -> String {
    let lines = text
        .split('\n')
        .map(|l| {
            if l.trim_end_matches('\r') == TODO_FOOTER {
                format!("  {l}")
            } else {
                l.to_owned()
            }
        })
        .collect::<Vec<_>>();
    format!("{}\n{TODO_FOOTER}", lines.join("\n"))
}

fn marker(text: &str, needle: &str) -> Option<(usize, usize)> {
    let mut start = 0;
    for line in text.split('\n') {
        if line.strip_suffix('\r').unwrap_or(line) == needle {
            return Some((start, start + line.len()));
        }
        start += line.len() + 1;
    }
    None
}

fn join(head: &str, tail: &str) -> String {
    let a = head.strip_suffix("\n\n").unwrap_or(head);
    let b = tail.strip_prefix("\n\n").unwrap_or(tail);
    match (a, b) {
        ("", s) | (s, "") => s.to_owned(),
        _ => format!("{a}\n\n{b}"),
    }
}

fn strip_text(text: &str) -> String {
    let clean = strip_leading_timestamp_prefixes(text);
    let Some((pos, _)) = marker(clean, TODO_HEADER) else {
        return text.into();
    };
    let start = text.len() - clean.len() + pos;
    if let Some((_, end)) = marker(&text[start..], TODO_FOOTER) {
        join(&text[..start], &text[start + end..])
    } else {
        text[..start].trim_end().into()
    }
}

pub fn strip_stale_todo_snapshot(content: &Value) -> Value {
    match content {
        Value::String(s) => strip_text(s).into(),
        Value::Array(parts) => Value::Array(
            parts
                .iter()
                .filter_map(|part| {
                    let mut p = part.clone();
                    if part["type"] == "text" {
                        if let Some(text) =
                            part["text"].as_str().filter(|v| v.contains(TODO_HEADER))
                        {
                            let clean = strip_text(text);
                            if clean.is_empty() {
                                return None;
                            }
                            p["text"] = clean.into();
                        }
                    }
                    Some(p)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn strip_stale_todo_snapshot_from_row(msg: &Value) -> Value {
    if let (Some(content), Some(prefix)) =
        (msg["content"].as_str(), msg[MERGED_TURN_PREFIX].as_str())
    {
        if let Some(tail) = content.strip_prefix(prefix) {
            if marker(strip_leading_timestamp_prefixes(prefix), TODO_HEADER).is_some()
                && marker(prefix, TODO_FOOTER).is_none()
            {
                return join(&strip_text(prefix), tail).into();
            }
        }
    }
    strip_stale_todo_snapshot(&msg["content"])
}

pub fn without_merged_todo_snapshot(msg: &Value) -> Value {
    let mut row = msg.clone();
    if let (Some(content), Some(prefix)) =
        (msg["content"].as_str(), msg[MERGED_TURN_PREFIX].as_str())
    {
        let header = format!("{TODO_HEADER}\n");
        if content.starts_with(&format!("{prefix}\n\n"))
            && (prefix.starts_with(&header) || prefix.contains(&format!("\n\n{header}")))
            && marker(prefix, TODO_FOOTER).is_some()
        {
            row["content"] = strip_text(content).into();
            row.as_object_mut()
                .unwrap()
                .remove("_todo_snapshot_synthetic");
        }
    }
    row
}

pub fn strip_stale_todo_snapshot_from_merge_prefix(row: &mut Value) {
    if let Some(prefix) = row[MERGED_TURN_PREFIX].as_str() {
        row[MERGED_TURN_PREFIX] = strip_text(prefix).into();
    }
}

pub fn todo_snapshot_is_only_content(content: &Value, stripped: &Value) -> bool {
    (content.is_string() && stripped.as_str().is_some_and(|s| s.trim().is_empty()))
        || (content.is_array() && stripped.as_array().is_some_and(Vec::is_empty))
}

crate::native::inputs::fields! {
    Message {
        content,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        content || "",
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Part {
        text_or_content ["text", "content"],
    }
}

crate::native::inputs::edits! {
    View {
        pop_todo_snapshot_synthetic remove ["_todo_snapshot_synthetic"] => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn never_drops_human_tail_or_images() {
        let prefix = format!("{TODO_HEADER}\n1. item");
        let row =
            json!({"content":format!("{prefix}\n\nactual question"),"_merged_turn_prefix":prefix});
        assert_eq!(strip_stale_todo_snapshot_from_row(&row), "actual question");
        let content = json!([{"type":"text","text":prefix},{"type":"image","id":"i"}]);
        assert_eq!(
            strip_stale_todo_snapshot(&content),
            json!([{"type":"image","id":"i"}])
        );
    }
    #[test]
    fn embedded_footer_cannot_close_a_snapshot() {
        let prefix = close_todo_snapshot(&format!("{TODO_HEADER}\n{TODO_FOOTER}\nitems"));
        let row = json!({"content":format!("{prefix}\n\nkeep"),"_merged_turn_prefix":prefix,"_todo_snapshot_synthetic":true});
        let clean = without_merged_todo_snapshot(&row);
        assert_eq!(clean["content"], "keep");
        assert!(clean.get("_todo_snapshot_synthetic").is_none());
        assert_eq!(row["_todo_snapshot_synthetic"], true);
    }
}
