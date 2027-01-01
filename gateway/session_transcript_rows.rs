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
