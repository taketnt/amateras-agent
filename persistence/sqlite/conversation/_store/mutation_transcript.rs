//! Retain rewound rows for audit. Session row_count is the physical append offset.
use super::{
    compaction_display::rewind_repaired_replies,
    todo::get_latest_todo_result,
    uid_carry::snapshot_display_links,
    uid_projection::{active, id, stored_rows},
    write_guards::write_guards_reject,
};
use rusqlite::{params, Error::InvalidQuery, Result, Transaction};
use serde_json::{json, Value};

pub fn rewind_in_transaction(
    tx: &Transaction<'_>,
    sid: &str,
    target: i64,
    expected_ids: &[i64],
    expected_content: &Value,
    revision: i64,
) -> Result<Vec<i64>> {
    rewind_with_handoff(
        tx,
        sid,
        target,
        expected_ids,
        expected_content,
        revision,
        None,
    )
    .map(|(ids, _)| ids)
}

pub(crate) fn rewind_with_handoff(
    tx: &Transaction<'_>,
    sid: &str,
    target: i64,
    expected_ids: &[i64],
    expected_content: &Value,
    revision: i64,
    handoff: Option<&Value>,
) -> Result<(Vec<i64>, Option<i64>)> {
    if target <= 0 || write_guards_reject(tx, sid, false)? {
        return Err(InvalidQuery);
    }
    let busy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=?1 AND status IN ('started','unknown')) OR EXISTS(SELECT 1 FROM worker_executions WHERE session_id=?1 AND status IN ('registered','running','unknown'))",[sid],|r|r.get(0))?;
    if busy {
        return Err(InvalidQuery);
    }
    let rows = stored_rows(tx, sid)?;
    let ids: Vec<_> = rows.iter().filter(|r| active(r)).filter_map(id).collect();
    if ids != expected_ids {
        return Err(InvalidQuery);
    }
    let start = ids.iter().position(|v| *v == target).ok_or(InvalidQuery)?;
    let row = rows
        .iter()
        .find(|r| id(r) == Some(target))
        .ok_or(InvalidQuery)?;
    if row["role"] != "user" || &row["content"] != expected_content {
        return Err(InvalidQuery);
    }
    let links = snapshot_display_links(tx, sid)?;
    rewind_repaired_replies(tx, sid, target)?;
    let mut update=tx.prepare("UPDATE messages SET body=json_set(body,'$.active',0,'$.compacted',0) WHERE session_id=?1 AND rowid=?2 AND coalesce(json_extract(body,'$.active'),1)=1")?;
    let steers: std::collections::HashSet<_> = rows
        .iter()
        .filter(|r| r["display_kind"] == "steer")
        .filter_map(id)
        .collect();
    for rid in &ids[start..] {
        if update.execute(params![sid, rid])? != 1 {
            return Err(InvalidQuery);
        }
        if !steers.contains(rid) {
            continue;
        }
        for earlier in links.get(rid).into_iter().flatten() {
            tx.execute("UPDATE messages SET body=json_set(body,'$.compacted',0) WHERE session_id=?1 AND rowid=?2 AND json_extract(body,'$.display_kind')='steer' AND json_extract(body,'$.display_order')=?3",params![sid,earlier,rid])?;
        }
    }

    let replacement = if let Some(summary) = handoff {
        if tx.execute(
            "INSERT INTO messages(session_id,seq,body) VALUES(?,?,?)",
            params![sid, rows.len(), summary.to_string()],
        )? != 1
        {
            return Err(InvalidQuery);
        }
        Some(tx.last_insert_rowid())
    } else {
        None
    };
    let todos = get_latest_todo_result(tx, sid, None)?
        .unwrap_or_else(|| json!({"revision":0,"todos":[]}).to_string());
    let state: Value = serde_json::from_str(&todos).map_err(|_| InvalidQuery)?;
    crate::todo::TodoStore::restore(&state).map_err(|_| InvalidQuery)?;
    let phase = if start == 0 && replacement.is_none() {
        "new"
    } else {
        "complete"
    };
    if tx.execute(
        "UPDATE sessions SET revision=revision+1,rewind_count=rewind_count+1,
        phase=?1,todos=?2,updated_at=CAST(strftime('%s','now') AS INTEGER),row_count=row_count+?6
        WHERE id=?3 AND revision=?4 AND archived=0 AND row_count=?5",
        params![
            phase,
            todos,
            sid,
            revision,
            rows.len(),
            replacement.is_some()
        ],
    )? != 1
    {
        return Err(InvalidQuery);
    }
    Ok((ids[start..].to_vec(), replacement))
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    TargetRow {
        role,
    }
}

crate::native::inputs::checks! {
    TargetRow {
        role_is_not_user ["role"] ne => "user",
    }
}
