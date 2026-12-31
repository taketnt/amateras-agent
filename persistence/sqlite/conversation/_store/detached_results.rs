//! Deduplicate detached user events within the writer snapshot, including compression ancestors.
use rusqlite::{params, OptionalExtension, Result, Transaction};
use serde_json::{json, Value};
use std::collections::HashSet;

pub(crate) fn compression_lineage(tx: &Transaction<'_>, sid: &str) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    let mut cursor = Some(sid.to_string());
    while let Some(id) = cursor {
        if !seen.insert(id.clone()) {
            break;
        }
        cursor = tx
            .query_row(
                "SELECT p.id FROM sessions c JOIN sessions p ON c.parent_session_id=p.id
            WHERE c.id=?1 AND p.end_reason='compression'",
                [&id],
                |r| r.get(0),
            )
            .optional()?;
        ids.push(id);
    }
    Ok(ids)
}

pub fn append_delegation_delivery(
    tx: &Transaction<'_>,
    sid: &str,
    content: &str,
    metadata: &Value,
    now: f64,
) -> Result<i64> {
    if metadata["delegation_id"].as_str().is_none_or(str::is_empty) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let kind = if metadata["presentation_suppressed"] == true {
        "hidden"
    } else {
        "async_delegation_complete"
    };
    append(tx, sid, content, kind, metadata, now, true)
}

pub fn append_completion_note(
    tx: &Transaction<'_>,
    sid: &str,
    admission: &str,
    content: &str,
    kind: &str,
    metadata: &Value,
    now: f64,
) -> Result<i64> {
    if admission.is_empty() || !metadata.is_object() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut meta = metadata.clone();
    meta["completion_admission"] = Value::from(admission);
    append(tx, sid, content, kind, &meta, now, false)
}

fn append(
    tx: &Transaction<'_>,
    sid: &str,
    content: &str,
    kind: &str,
    metadata: &Value,
    now: f64,
    delegated: bool,
) -> Result<i64> {
    if !now.is_finite() || sid.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    super::turn_clock::ensure_turn_clock_schema(tx)?;
    for id in compression_lineage(tx, sid)? {
        let found: Option<i64> = if delegated {
            tx.query_row("SELECT rowid FROM messages WHERE session_id=?1 AND json_extract(body,'$.display_kind') IN ('hidden','async_delegation_complete')
                AND json_extract(body,'$.display_metadata.delegation_id')=?2 AND coalesce(json_extract(body,'$.display_metadata.delivery_notice'),'')=?3 ORDER BY seq LIMIT 1",
                params![id,metadata["delegation_id"].as_str(),metadata["delivery_notice"].as_str().unwrap_or("")],|r|r.get(0)).optional()?
        } else {
            tx.query_row("SELECT rowid FROM messages WHERE session_id=?1 AND json_extract(body,'$.display_metadata.completion_admission')=?2 ORDER BY seq LIMIT 1",
                params![id,metadata["completion_admission"].as_str()],|r|r.get(0)).optional()?
        };
        if let Some(row) = found {
            return Ok(row);
        }
    }
    for id in super::turn_clock::conversation(tx, sid, true)? {
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM session_turn_leases WHERE conversation_id=?1 AND expires_at>?2)
             OR EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=?1 AND status='started')",
             params![id,now],|r|r.get::<_,bool>(0))? {return Err(rusqlite::Error::InvalidQuery);}
    }
    let seq:i64=tx.query_row("SELECT row_count FROM sessions WHERE id=?1 AND archived=0 AND coalesce(end_reason,'')!='compression'
        AND row_count=(SELECT count(*) FROM messages WHERE session_id=?1)",[sid],|r|r.get(0))?;
    let uid: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    let row = json!({"role":"user","content":content,"display_kind":kind,"display_metadata":metadata,"timestamp":now,"message_uid":uid});
    tx.execute(
        "INSERT INTO messages(session_id,seq,body) VALUES(?1,?2,?3)",
        params![sid, seq, row.to_string()],
    )?;
    let rowid = tx.last_insert_rowid();
    tx.execute("UPDATE sessions SET row_count=row_count+1,revision=revision+1,updated_at=cast(?2 AS INTEGER),last_active=?2 WHERE id=?1",params![sid,now])?;
    Ok(rowid)
}

crate::native::inputs::fields! {
    Metadata {
        delegation_id,
        delivery_notice => "",
        presentation_suppressed,
    }
}
