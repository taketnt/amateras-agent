//! Transcript access for a caller-authorized session resolved by the gateway.
use crate::persistence::{
    conversation::messages::{TranscriptCursor, TranscriptRead, TranscriptView},
    sqlite::conversation::_store::transcript_paging::get_messages_page,
};
use rusqlite::Connection;
use serde_json::{json, Value};

pub fn message_response(source: &Value) -> Value {
    let row = super::api_server::project_client_message(source);
    let mut result = json!({});
    for name in [
        "id",
        "session_id",
        "role",
        "content",
        "tool_call_id",
        "tool_calls",
        "tool_name",
        "timestamp",
        "token_count",
        "finish_reason",
        "reasoning",
        "reasoning_content",
        "display_kind",
        "content_truncated",
        "content_bytes",
        "content_chars",
    ] {
        if let Some(value) = row.get(name) {
            result[name] = value.clone()
        }
    }
    if let Some(id) = source["_row_id"].as_i64() {
        result["id"] = json!(id)
    }
    result
}
pub fn forked_messages(rows: &[Value]) -> Vec<Value> {
    let mut rows = rows.to_vec();
    for row in &mut rows {
        if row["role"] == "assistant" {
            if let Some(metadata) = row
                .get_mut("display_metadata")
                .and_then(Value::as_object_mut)
            {
                metadata.remove("model_only");
                if metadata.is_empty() {
                    row["display_metadata"] = Value::Null
                }
            }
        }
    }
    rows
}
fn integer(raw: &Value) -> Result<Option<i64>, &'static str> {
    if raw.is_null() {
        return Ok(None);
    }
    raw.as_i64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|v| *v >= 0)
        .map(Some)
        .ok_or("invalid_pagination")
}
pub fn transcript_read(query: &Value) -> Result<TranscriptRead, &'static str> {
    let order = query["order"].as_str();
    if !matches!(order, None | Some("oldest" | "latest")) {
        return Err("invalid_pagination");
    }
    let requested = integer(&query["limit"])?;
    let offset = integer(&query["offset"])?.unwrap_or(0);
    let preview = if query["tool_preview_chars"] == "" {
        None
    } else {
        integer(&query["tool_preview_chars"])?
    };
    if preview.is_some_and(|n| !(1..=65536).contains(&n)) {
        return Err("invalid_pagination");
    }
    let include = query["include_compacted"] == true
        || query["include_compacted"].as_str().is_some_and(|s| {
            matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
        });
    let view = if include {
        TranscriptView::Display
    } else {
        TranscriptView::Active
    };
    let cursor = if let Some(raw) = query.get("before_cursor").filter(|v| !v.is_null()) {
        if order == Some("oldest") || offset != 0 {
            return Err("invalid_pagination");
        }
        let c = TranscriptCursor::decode(raw.as_str().ok_or("invalid_pagination")?)
            .map_err(|_| "invalid_pagination")?;
        if c.view != view {
            return Err("invalid_pagination");
        }
        Some(c)
    } else {
        None
    };
    let latest =
        order == Some("latest") || cursor.is_some() || (order.is_none() && requested.is_none());
    Ok(TranscriptRead {
        view,
        latest,
        limit: Some(requested.unwrap_or(500).min(500)),
        offset,
        after_id: None,
        before_cursor: cursor,
        include_lineage: true,
        tool_preview_chars: preview,
        extra_whole_tool_names: Default::default(),
    })
}
pub fn read_session_messages_response(
    db: &Connection,
    sid: &str,
    query: &Value,
) -> Result<Value, &'static str> {
    let read = transcript_read(query)?;
    let page = get_messages_page(db, sid, &read).map_err(|e| match e {
        rusqlite::Error::InvalidQuery => "invalid_pagination",
        _ => "storage_unavailable",
    })?;
    let mut pagination = json!({"limit":read.limit,"offset":read.offset,
        "order":if read.latest{"latest"}else{"oldest"},"returned":page.rows.len()});
    if read.latest {
        pagination["has_more"] = json!(page.has_more);
        pagination["next_cursor"] = json!(page
            .next_cursor
            .as_ref()
            .map(TranscriptCursor::encode)
            .transpose()?);
    }
    Ok(
        json!({"object":"list","session_id":sid,"data":page.rows.iter().map(message_response).collect::<Vec<_>>(),"pagination":pagination}),
    )
}
pub fn read_session_single_message_response(
    db: &Connection,
    sid: &str,
    id: i64,
) -> Result<Value, &'static str> {
    if id <= 0 {
        return Err("message_not_found");
    }
    let mut read = transcript_read(&json!({"include_compacted":true,"order":"latest"}))?;
    loop {
        let page = get_messages_page(db, sid, &read).map_err(|_| "storage_unavailable")?;
        if let Some(row) = page
            .rows
            .iter()
            .find(|row| row["_row_id"].as_i64().or_else(|| row["id"].as_i64()) == Some(id))
        {
            return Ok(
                json!({"object":"amateras.message","session_id":sid,"data":message_response(row)}),
            );
        }
        if !page.has_more {
            return Err("message_not_found");
        }
        let next = page.next_cursor.ok_or("invalid_pagination")?;
        if read.before_cursor.as_ref() == Some(&next) {
            return Err("invalid_pagination");
        }
        read.before_cursor = Some(next);
    }
}

crate::native::inputs::fields! {
    Message {
        display_metadata,
        role,
    }
}

crate::native::inputs::assign! {
    Message {
        set_display_metadata ["display_metadata"],
    }
    Pagination {
        set_has_more ["has_more"],
        set_next_cursor ["next_cursor"],
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_assistant ["role"] eq => "assistant",
    }
}
