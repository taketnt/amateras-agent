//! Explicit, resumable migration of provable terminal content-refusal runs.
//! Keep original evidence and present a refusal notice for the user prompt.
use super::{
    sql_common::resume_lineage_ids,
    timeline::prompt_text,
    uid_projection::{active, flag, id, stored_rows},
    write_guards::write_guards_reject,
};
use crate::persistence::conversation::messages::{
    CONTENT_REFUSED_DISPLAY_KIND, CONTENT_REFUSED_METADATA_KEY, CONTENT_REFUSED_NOTICE,
};
use rusqlite::{params, Connection, OptionalExtension, Result, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

pub const LEGACY_REFUSAL_REPAIR_DONE: &str = "legacy_refusal_repair";
const CURSOR: &str = "legacy_refusal_repair_session_cursor";
const COMPLETE: &str = "legacy_refusal_repair_scanned";
const PENDING: &str = "legacy_refusal_repair_pending";

fn meta(db: &Connection, key: &str) -> Result<Option<String>> {
    db.query_row("SELECT value FROM state_meta WHERE key=?", [key], |r| {
        r.get(0)
    })
    .optional()
}
fn put(tx: &Transaction<'_>, key: &str, value: &str) -> Result<()> {
    tx.execute("INSERT INTO state_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value])?;
    Ok(())
}

fn refused(r: &Value) -> bool {
    r["role"] == "assistant"
        && r["display_kind"] == "failed_turn"
        && r["display_metadata"]["error_surface"]["code"] == "content_policy_blocked"
}
fn final_reply(r: &Value) -> bool {
    r["role"] == "assistant"
        && (r["display_kind"].is_null() || r["display_kind"] == "")
        && (r["tool_calls"].is_null()
            || r["tool_calls"] == ""
            || r["tool_calls"] == "[]"
            || r["tool_calls"].as_array().is_some_and(Vec::is_empty))
}

pub struct LockedTurn {
    pub prompt: Option<i64>,
    pub rows: Vec<i64>,
}

pub fn locked_tail(rows: &[Value]) -> Option<Vec<LockedTurn>> {
    let end = rows
        .iter()
        .rposition(|r| r["display_kind"] == "failed_turn" || final_reply(r))?;
    if !refused(&rows[end]) {
        return None;
    }
    let start = rows[..end]
        .iter()
        .rposition(final_reply)
        .map_or(0, |i| i + 1);
    if start == 0 && rows[..end].iter().any(|r| r["role"] == "tool") {
        return None;
    }
    let mut plan = Vec::new();
    for turn in rows[start..=end].split_inclusive(|r| r["display_kind"] == "failed_turn") {
        if !refused(turn.last()?) {
            if !plan.is_empty() {
                return None;
            }
            continue;
        }
        let head = turn.first()?;
        if head["role"] != "user"
            || flag(&head["_compressed_summary"])
            || head["content"].as_str().is_some_and(|s| {
                s.trim_start().starts_with("[CONTEXT COMPACTION")
                    || s.trim_start().starts_with("[CONTEXT SUMMARY]")
            })
        {
            return None;
        }
        let prompt = if prompt_text(head).is_some() {
            Some(id(head)?)
        } else {
            None
        };
        plan.push(LockedTurn {
            prompt,
            rows: turn.iter().map(id).collect::<Option<Vec<_>>>()?,
        });
    }
    (!plan.is_empty()).then_some(plan)
}

#[derive(Debug, Clone, Copy)]
pub enum Outcome {
    Skipped,
    Deferred,
    Repaired,
}

fn repair_session(tx: &Transaction<'_>, sid: &str) -> Result<Outcome> {
    let eligible:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sessions s WHERE s.id=?1 AND s.archived=0
        AND coalesce(s.end_reason,'')<>'compression' AND coalesce(s.source,'') NOT IN ('subagent','cron','batch','kanban','curator','tool')
        AND (s.model_config IS NULL OR CASE WHEN json_valid(s.model_config) THEN json_extract(s.model_config,'$._delegate_from') IS NULL ELSE 0 END)
        AND (s.parent_session_id IS NULL OR EXISTS(SELECT 1 FROM sessions p WHERE p.id=s.parent_session_id AND p.end_reason='compression')
        OR CASE WHEN json_valid(s.model_config) THEN coalesce(json_extract(s.model_config,'$._branched_from'),json_extract(s.model_config,'$._reset_from')) IS NOT NULL ELSE 0 END))",
        [sid],|r|r.get(0))?;
    if !eligible {
        return Ok(Outcome::Skipped);
    }
    for prior in resume_lineage_ids(tx, sid)? {
        if prior != sid && stored_rows(tx, &prior)?.iter().any(refused) {
            return Ok(Outcome::Skipped);
        }
    }
    let mut rows = stored_rows(tx, sid)?;
    if rows.iter().any(|r| !active(r) && refused(r)) {
        return Ok(Outcome::Skipped);
    }
    rows.retain(|r| active(r) && r["role"] != "system" && r["role"] != "session_meta");
    let Some(plan) = locked_tail(&rows) else {
        return Ok(Outcome::Skipped);
    };
    if write_guards_reject(tx, sid, false)? {
        return Ok(Outcome::Deferred);
    }
    for turn in plan {
        for k in turn.rows {
            let mut row = rows
                .iter()
                .find(|r| id(r) == Some(k))
                .ok_or(rusqlite::Error::InvalidQuery)?
                .clone();
            let m = row.as_object_mut().ok_or(rusqlite::Error::InvalidQuery)?;
            m.remove("_row_id");
            m.remove("session_id");
            row["active"] = 0.into();
            row["compacted"] = 0.into();
            if turn.prompt == Some(k) {
                if !row["display_metadata"].is_null() && !row["display_metadata"].is_object() {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                row["compacted"] = 1.into();
                row["display_kind"] = CONTENT_REFUSED_DISPLAY_KIND.into();
                row["display_metadata"][CONTENT_REFUSED_METADATA_KEY] =
                    json!({"notice":CONTENT_REFUSED_NOTICE});
            }
            if tx.execute(
                "UPDATE messages SET body=?3 WHERE session_id=?1 AND rowid=?2",
                params![sid, k, row.to_string()],
            )? != 1
            {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
        }
    }
    // row_count is the physical length of the sequence, including archived evidence.
    tx.execute("UPDATE sessions SET revision=revision+1 WHERE id=?1", [sid])?;
    Ok(Outcome::Repaired)
}

#[derive(Default, Debug)]
pub struct RepairCounts {
    pub repaired: usize,
    pub skipped: usize,
    pub deferred: usize,
}

pub fn repair_legacy_refused_turns(db: &mut Connection) -> Result<RepairCounts> {
    let mut counts = RepairCounts::default();
    if meta(db, LEGACY_REFUSAL_REPAIR_DONE)?.is_some() {
        return Ok(counts);
    }
    let start = Instant::now();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if meta(&tx, LEGACY_REFUSAL_REPAIR_DONE)?.is_some() {
        return Ok(counts);
    }
    let mut cursor = meta(&tx, CURSOR)?.unwrap_or_default();
    let mut complete = meta(&tx, COMPLETE)?.is_some();
    let mut queue: Vec<String> =
        serde_json::from_str(&meta(&tx, PENDING)?.unwrap_or_else(|| "[]".to_owned()))
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
    if !complete {
        let mut q=tx.prepare("SELECT s.id,EXISTS(SELECT 1 FROM messages m WHERE m.session_id=s.id AND instr(m.body,'content_policy_blocked')>0)
            FROM sessions s WHERE s.id>?1 ORDER BY s.id LIMIT 250")?;
        let mut rows = q.query([&cursor])?;
        let mut n = 0;
        while let Some(r) = rows.next()? {
            cursor = r.get(0)?;
            n += 1;
            if r.get::<_, bool>(1)? {
                queue.push(cursor.clone());
            }
        }
        complete = n < 250;
    }
    let mut seen = HashSet::new();
    let mut keep = Vec::new();
    for sid in queue {
        if !seen.insert(sid.clone()) {
            continue;
        }
        if seen.len() > 1 && start.elapsed() >= Duration::from_secs(1) {
            keep.push(sid);
            continue;
        }
        match repair_session(&tx, &sid)? {
            Outcome::Skipped => counts.skipped += 1,
            Outcome::Repaired => counts.repaired += 1,
            Outcome::Deferred => {
                counts.deferred += 1;
                keep.push(sid);
            }
        }
    }
    if complete && keep.is_empty() {
        put(&tx, LEGACY_REFUSAL_REPAIR_DONE, "1")?;
        tx.execute(
            "DELETE FROM state_meta WHERE key IN (?1,?2,?3)",
            params![CURSOR, COMPLETE, PENDING],
        )?;
    } else {
        put(&tx, CURSOR, &cursor)?;
        put(&tx, PENDING, &json!(keep).to_string())?;
        if complete {
            put(&tx, COMPLETE, "1")?;
        }
    }
    tx.commit()?;
    Ok(counts)
}

pub fn advance_legacy_refusal_repair(db: &mut Connection) -> Option<RepairCounts> {
    repair_legacy_refused_turns(db).ok()
}

pub const DISCOVER_BATCH: usize = 250;
pub const SCAN_BUDGET_S: f64 = 1.0;

crate::native::inputs::required! {
    Counts {
        deferred,
        repaired,
    }
    Head {
        content,
        display_kind,
        id,
        role,
    }
    Row {
        display_kind,
        display_metadata,
        role,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Surface {
        code,
    }
}
