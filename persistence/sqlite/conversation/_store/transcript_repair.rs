//! Compare an immutable snapshot of the replay payload inside the writer transaction.
use super::uid_projection::active;
use rusqlite::{params, Connection, Error::InvalidQuery, OptionalExtension, Result, Transaction};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const REPLAY_SIDECARS: [&str; 5] = [
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
];
pub fn transcript_row_snapshot(row: &Value) -> String {
    let mut hash = Sha256::new();
    for name in [
        "content",
        "tool_calls",
        "tool_name",
        "tool_call_id",
        "finish_reason",
        "effect_disposition",
        "_compressed_summary",
        "token_count",
        "observed",
        "_tool_call_uids",
        "absorbed_message_uids",
    ]
    .into_iter()
    .chain(REPLAY_SIDECARS)
    {
        let encoded = row[name].to_string();
        hash.update((encoded.len() as u64).to_be_bytes());
        hash.update(encoded.as_bytes());
    }
    format!("{:x}", hash.finalize())[..32].into()
}

pub fn active_message_row(db: &Connection, sid: &str, rowid: i64) -> Result<Option<Value>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT body FROM messages WHERE session_id=?1 AND rowid=?2",
            params![sid, rowid],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = raw else { return Ok(None) };
    let row: Value = serde_json::from_str(&raw).map_err(|_| InvalidQuery)?;
    if !row.is_object() {
        return Err(InvalidQuery);
    }
    Ok(active(&row).then_some(row))
}
pub fn stamp_inserted_row_snapshots(
    db: &Connection,
    sid: &str,
    messages: &mut [Value],
) -> Result<()> {
    for row in messages {
        if let Some(id) = row["_row_id"].as_i64() {
            if let Some(stored) = active_message_row(db, sid, id)? {
                row["_db_row_snapshot"] = transcript_row_snapshot(&stored).into();
            }
        }
    }
    Ok(())
}
pub struct Repair<'a> {
    pub id: i64,
    pub role: &'a str,
    pub snapshot: &'a str,
    pub replacement: &'a Value,
}

pub(crate) fn rewrite_row(
    tx: &Transaction<'_>,
    sid: &str,
    repair: &Repair<'_>,
    content_only: bool,
) -> Result<()> {
    let mut stored = active_message_row(tx, sid, repair.id)?.ok_or(InvalidQuery)?;
    let patch = repair.replacement;
    if stored["role"] != repair.role
        || transcript_row_snapshot(&stored) != repair.snapshot
        || !patch.is_object()
    {
        return Err(InvalidQuery);
    }
    for k in [
        "role",
        "message_uid",
        "tool_call_id",
        "_tool_call_uid",
        "timestamp",
        "active",
    ] {
        if patch.get(k).is_some_and(|v| v != &stored[k]) {
            return Err(InvalidQuery);
        }
    }
    if let Some(value) = patch.get("content") {
        stored["content"] = value.clone();
    }
    if !content_only {
        for k in REPLAY_SIDECARS.into_iter().chain([
            "finish_reason",
            "tool_calls",
            "tool_name",
            "token_count",
        ]) {
            if let Some(v) = patch.get(k) {
                stored[k] = v.clone();
            }
        }
    }
    if tx.execute(
        "UPDATE messages SET body=?1 WHERE session_id=?2 AND rowid=?3",
        params![stored.to_string(), sid, repair.id],
    )? != 1
    {
        return Err(InvalidQuery);
    }
    Ok(())
}

pub fn resolve_and_repair_transcript_batch(
    db: &mut Connection,
    sid: &str,
    repairs: &[Repair<'_>],
) -> Result<usize> {
    super::prune_rewrite::apply_updates(db, sid, repairs, &[], false)
}

pub const ORDERED_LIVE_MISSING_METADATA: &[&str] = &["display_kind", "display_metadata"];

crate::native::inputs::fields! {
    Msg {
        codex_reasoning_items,
        content,
        row_id ["_row_id"],
    }
}

crate::native::inputs::required! {
    FinalRow {
        timestamp,
    }
    Peer {
        display_order,
        id,
    }
    Row {
        active,
        codex_reasoning_items,
        content,
        display_identity,
        id,
        message_uid,
        role,
        timestamp,
    }
    Serialized {
        codex_reasoning_items,
        content,
        display_identity,
        display_metadata,
    }
    TargetRow {
        active,
        compacted,
        content,
        display_identity,
        id,
        timestamp,
    }
}

crate::native::inputs::assign! {
    Msg {
        set_row_id ["_row_id"],
        set_timestamp ["timestamp"],
    }
    Serialized {
        set_codex_reasoning_items ["codex_reasoning_items"],
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_assistant ["role"] eq => "assistant",
    }
}
