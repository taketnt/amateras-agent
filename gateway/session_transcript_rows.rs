use crate::persistence::sqlite::conversation::_store::{
    stored_reads::transcript_handoff_rows, uid_projection::id,
};
use rusqlite::{Connection, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
pub const ROW_KIND_MESSAGE: &str = "message";
pub const ROW_KIND_COMPACTION: &str = "compaction";
pub fn handoff_row(message: &Value, summary: &Value) -> Value {
    let mut row = json!({"row_kind":ROW_KIND_COMPACTION,"role":"system","text":summary["summary"],
        "compacted_messages":summary["compacted_messages"],"row_id":id(message)});
    if let Some(ts) = message["timestamp"].as_f64().filter(|v| *v > 0.) {
        row["timestamp"] = json!(ts);
    }
    row
}
pub fn handoff_occurrence(message: &Value) -> (Option<String>, String) {
    (
        message["message_uid"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned),
        message["content"].to_string(),
    )
}
pub fn page_handoffs(
    db: &Connection,
    rows: &[Value],
    segments: &[String],
    summary: impl Fn(&Value) -> Option<Value>,
) -> Result<Vec<Vec<Value>>> {
    let ids: Vec<_> = rows.iter().filter_map(id).collect();
    let found = transcript_handoff_rows(db, &ids, segments)?;
    let mut seen = HashSet::new();
    Ok(rows
        .iter()
        .map(|r| {
            let mut mine = vec![];
            if let Some(messages) = id(r).and_then(|k| found.get(&k)) {
                for m in messages {
                    if let Some(s) = summary(m) {
                        if seen.insert(handoff_occurrence(m)) {
                            mine.push(handoff_row(m, &s));
                        }
                    }
                }
            }
            mine
        })
        .collect())
}
pub fn project_entries(
    entries: Vec<(&str, Value)>,
    mut project: impl FnMut(Value) -> Option<Value>,
) -> Vec<Value> {
    entries
        .into_iter()
        .filter_map(|(kind, row)| {
            if kind == ROW_KIND_COMPACTION {
                return Some(row);
            }
            let mut view = project(row)?;
            if !view.is_object() {
                return None;
            }
            view["row_kind"] = json!(ROW_KIND_MESSAGE);
            Some(view)
        })
        .collect()
}

crate::native::inputs::fields! {
    Message {
        content,
        message_uid || null,
        timestamp,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        display_metadata,
        role,
        row_id ["_row_id"],
        text,
    }
}

crate::native::inputs::required! {
    Summary {
        summary,
    }
}

crate::native::inputs::assign! {
    Row {
        set_timestamp ["timestamp"],
    }
}

crate::native::inputs::checks! {
    Row {
        role_is_system ["role"] eq => "system",
    }
}

/// Only accept embedded raster images. History reads never dereference a
/// filesystem path or fetch a remote URL supplied by a stored message.
fn image_part(part: &Value) -> Option<Value> {
    use crate::hermes_cli::web_routers::chat_image_decode::{decode_data_url, extension};
    let raw = part["image_url"]["url"]
        .as_str()
        .or_else(|| part["image_url"].as_str())?;
    let (bytes, mime) = decode_data_url(raw, 1024 * 1024).ok()?;
    if !matches!(
        (mime, extension(&bytes)?),
        ("image/png", ".png")
            | ("image/jpeg", ".jpg")
            | ("image/webp", ".webp")
            | ("image/gif", ".gif")
    ) {
        return None;
    }
    Some(json!({"type":"image_url","image_url":{"url":raw.trim()}}))
}

/// Build a new wire object. Storage metadata, provider state and tool
/// arguments must never be copied wholesale into a preview.
pub fn display_row(message: Value, inline_images: bool) -> Option<Value> {
    use crate::agent::compaction::ui::display::project_compaction_message_for_display;
    use crate::persistence::sqlite::conversation::_store::uid_projection::flag;
    if message["display_kind"] == "hidden"
        || flag(&message["display_metadata"]["model_only"])
        || flag(&message["display_metadata"]["compaction_inflight_task_restatement"])
    {
        return None;
    }
    let row = project_compaction_message_for_display(&message)?;
    let role = row["role"].as_str()?;
    if !matches!(role, "user" | "assistant" | "tool" | "system") {
        return None;
    }
    let mut out = json!({"role":role});
    for key in ["name", "tool_call_id", "display_kind"] {
        if let Some(s) = row[key].as_str().filter(|s| s.len() <= 1024) {
            out[key] = json!(s);
        }
    }
    if let Some(ts) = row["timestamp"]
        .as_f64()
        .filter(|ts| ts.is_finite() && *ts >= 0.)
    {
        out["timestamp"] = json!(ts);
    }
    let mut parts = vec![];
    let mut text = vec![];
    match &row["content"] {
        Value::String(s) => text.push(s.as_str()),
        Value::Array(items) => {
            for part in items {
                if part["type"] == "image_url" {
                    if inline_images {
                        if let Some(image) = image_part(part) {
                            parts.push(image);
                        }
                    }
                } else if part.is_string()
                    || matches!(
                        part["type"].as_str(),
                        Some("text" | "input_text" | "output_text")
                    )
                {
                    if let Some(s) = part.as_str().or_else(|| part["text"].as_str()) {
                        text.push(s);
                        parts.push(json!({"type":"text","text":s}));
                    }
                }
            }
        }
        _ => {}
    }
    out["text"] = json!(text.join(" "));
    if inline_images && !parts.is_empty() {
        out["content"] = json!(parts);
    }
    if role == "assistant" {
        let calls: Vec<_> = row["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .filter_map(|call| {
                let id = call["id"].as_str()?;
                let name = call["function"]["name"].as_str()?;
                (id.len() <= 1024 && name.len() <= 1024)
                    .then(|| json!({"id":id,"function":{"name":name}}))
            })
            .collect();
        if !calls.is_empty() {
            out["tool_calls"] = json!(calls);
        }
    }
    Some(out)
}
