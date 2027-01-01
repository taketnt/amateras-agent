use rusqlite::{params, Connection, Transaction};
use serde_json::Value;

pub(super) fn append_batch(
    tx: &Transaction<'_>,
    id: &str,
    offset: usize,
    rows: &[Value],
) -> Result<(), String> {
    let mut insert = tx
        .prepare("INSERT INTO messages(session_id,seq,body) VALUES (?1,?2,?3)")
        .map_err(|e| e.to_string())?;
    for (i, row) in rows.iter().enumerate() {
        insert
            .execute(params![id, offset + i, row.to_string()])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Original rows only. Sequence repair before eligibility checks would hide missing results.
pub(super) fn read_resume(
    db: &Connection,
    id: &str,
    count: usize,
    limit: usize,
) -> Result<Vec<Value>, String> {
    // Check actual rows before decoding any message. Never truncate a tool batch.
    let actual: usize = db
        .query_row(
            "SELECT count(*) FROM messages WHERE session_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    super::_store::core::check_resume_limit(actual, limit)?;
    if actual != count {
        return Err("incomplete transcript".into());
    }
    let mut query = db
        .prepare("SELECT seq,body FROM messages WHERE session_id=?1 ORDER BY seq")
        .map_err(|e| e.to_string())?;
    let rows = query
        .query_map([id], |row| {
            Ok((row.get::<_, usize>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut result = vec![];
    let mut inactive = 0;
    for (expected, row) in rows.enumerate() {
        let (seq, text) = row.map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if seq != expected || !matches!(value["role"].as_str(), Some("user" | "assistant" | "tool"))
        {
            return Err("invalid stored transcript".into());
        }
        if super::_store::uid_projection::active(&value) {
            result.push(value);
        } else {
            inactive += 1;
        }
    }
    if result.len() + inactive != count {
        return Err("incomplete transcript".into());
    }
    Ok(result)
}

crate::native::inputs::fields! {
    Msg {
        display_metadata,
        timestamp,
        tool_call_uid ["_tool_call_uid"],
        tool_call_uids ["_tool_call_uids"],
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        absorbed_message_uids,
        active,
        api_content,
        canonical_row ["_canonical_row"],
        codex_message_items,
        codex_reasoning_items,
        compacted,
        compressed_summary ["_compressed_summary"],
        content,
        content_bytes,
        content_chars,
        content_truncated,
        display_kind,
        display_metadata,
        effect_disposition,
        finish_reason,
        message_uid,
        observed,
        platform_message_id,
        reasoning,
        reasoning_content,
        reasoning_details,
        tool_call_id,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::required! {
    Around {
        messages_after,
        messages_before,
        window,
    }
    Msg {
        role,
    }
    Page {
        after_row_id,
        has_more,
        has_newer,
        has_older,
        limit,
        next_cursor,
        offset,
        returned,
        row_id,
        total,
    }
    Report {
        backup_path,
        dry_run,
        row_ids,
        rows_affected,
    }
    Result {
        entries,
        messages,
        pagination,
    }
    Row {
        active,
        compacted,
        cooldown_until,
        error,
        id,
        role,
        session_exists,
        session_id,
        superseded,
        timestamp,
        tool_call_uids,
    }
    View {
        bookend_end,
        bookend_start,
        messages_after,
        messages_before,
        window,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        row_id ["_row_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Canonical {
        metadata_only ["_metadata_only"],
    }
}

crate::native::inputs::assign! {
    Msg {
        set_absorbed_message_uids ["_absorbed_message_uids"],
        set_absorbed_row_ids ["_absorbed_row_ids"],
        set_compressed_summary ["_compressed_summary"] => true,
        set_data_use ["data_use"],
        set_db_persisted ["_db_persisted"] => true,
        set_display_metadata ["display_metadata"],
        set_message_uid ["message_uid"],
        set_observed ["observed"] => true,
        set_row_id ["_row_id"],
        set_timestamp ["timestamp"],
        set_tool_call_id ["tool_call_id"],
        set_tool_call_ids ["tool_call_ids"],
        set_tool_call_uid ["_tool_call_uid"],
        set_tool_call_uids ["_tool_call_uids"],
        set_tool_calls ["tool_calls"],
    }
}

crate::native::inputs::checks! {
    Row {
        compressed_summary_is_true ["_compressed_summary"] eq => true,
        has_compressed_summary ["_compressed_summary"] truthy,
        has_content_truncated ["content_truncated"] truthy,
        has_observed ["observed"] truthy,
    }
}
