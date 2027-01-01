use super::{
    transcript_repair::{active_message_row, rewrite_row, transcript_row_snapshot, Repair},
    write_guards::write_guards_reject,
};
use rusqlite::{
    params, Connection, Error::InvalidQuery, OptionalExtension, Result, TransactionBehavior,
};
use serde_json::Value;
use std::collections::HashSet;

pub fn held_row_mismatches(db: &Connection, sid: &str, held: &[Value]) -> Result<Vec<i64>> {
    let mut mismatches = Vec::new();
    for row in held {
        let rid = match row["_row_id"].as_i64().filter(|id| *id > 0) {
            Some(id) => id,
            None => {
                let Some(uid) = row["message_uid"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Some(id)=db.query_row("SELECT rowid FROM messages WHERE session_id=?1 AND json_extract(body,'$.message_uid')=?2 AND json_extract(body,'$.role')=?3 AND coalesce(json_extract(body,'$.active'),1)=1 ORDER BY rowid DESC LIMIT 1",params![sid,uid,row["role"].as_str()],|r|r.get::<_,i64>(0)).optional()? else{return Err(InvalidQuery)};
                id
            }
        };
        let Some(stored) = active_message_row(db, sid, rid)? else {
            mismatches.push(rid);
            continue;
        };
        if row["role"] != stored["role"]
            || row["_db_row_snapshot"]
                .as_str()
                .is_some_and(|s| s != transcript_row_snapshot(&stored))
            || row["_db_row_snapshot"].is_null() && row["content"] != stored["content"]
        {
            mismatches.push(rid);
        }
    }
    Ok(mismatches)
}

pub(crate) fn apply_updates(
    db: &mut Connection,
    sid: &str,
    repairs: &[Repair<'_>],
    held: &[Value],
    content_only: bool,
) -> Result<usize> {
    if repairs.is_empty() {
        return Ok(0);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if write_guards_reject(&tx, sid, false)? || !held_row_mismatches(&tx, sid, held)?.is_empty() {
        return Err(InvalidQuery);
    }
    let mut touched = HashSet::new();
    for repair in repairs {
        if !touched.insert(repair.id) {
            return Err(InvalidQuery);
        }
        rewrite_row(&tx, sid, repair, content_only)?;
    }
    if tx.execute(
        "UPDATE sessions SET revision=revision+1 WHERE id=? AND archived=0",
        [sid],
    )? != 1
    {
        return Err(InvalidQuery);
    }
    tx.commit()?;
    Ok(touched.len())
}

pub fn rewrite_pruned_rows(
    db: &mut Connection,
    sid: &str,
    repairs: &[Repair<'_>],
    held: &[Value],
) -> Result<usize> {
    apply_updates(db, sid, repairs, held, true)
}

pub fn matches_prune_fixed_columns(value: &str) -> bool {
    matches!(
        value,
        "session_id" | "role" | "tool_call_id" | "timestamp" | "active" | "display_identity"
    )
}

crate::native::inputs::fields! {
    Message {
        content,
        row_id ["_row_id"],
        tool_call_id,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        id,
    }
}

crate::native::inputs::required! {
    Original {
        tool_call_id,
    }
    Row {
        active,
        content,
        display_identity,
        display_order,
        id,
        role,
        timestamp,
        tool_call_id,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Original {
        content,
        role,
        row_id ["_row_id"],
        tool_call_id,
        tool_calls,
    }
    Replacement {
        role,
        tool_calls,
    }
}
