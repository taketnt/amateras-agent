//! Admission checks for destructive transcript mutations in the writer's transaction.
use super::sql_common::resume_lineage_ids;
use rusqlite::{params, Result, Transaction};
use std::collections::HashSet;

pub fn write_guards_reject(
    tx: &Transaction<'_>,
    sid: &str,
    allow_closed_compression_parent: bool,
) -> Result<bool> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| rusqlite::Error::InvalidQuery)?
        .as_secs_f64();
    tx.execute(
        "DELETE FROM compression_locks WHERE session_id=? AND expires_at<=?",
        params![sid, now],
    )?;
    let locked: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM compression_locks WHERE session_id=?)",
        [sid],
        |r| r.get(0),
    )?;
    if locked {
        return Ok(true);
    }
    let ids = resume_lineage_ids(tx, sid)?;
    if ids.len() >= 100 {
        return Ok(true);
    }
    let root = ids.first().ok_or(rusqlite::Error::InvalidQuery)?;
    tx.execute(
        "DELETE FROM session_turn_leases WHERE conversation_id=? AND expires_at<=?",
        params![root, now],
    )?;
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_turn_leases WHERE conversation_id=?1)
        OR (?2=0 AND EXISTS(SELECT 1 FROM sessions WHERE id=?3 AND end_reason='compression'))",
        params![root, allow_closed_compression_parent, sid],
        |r| r.get(0),
    )
}
pub fn guarded_ids(tx: &Transaction<'_>, ids: &[String]) -> Result<HashSet<String>> {
    let mut guarded = HashSet::new();
    for sid in ids {
        if write_guards_reject(tx, sid, true)? {
            guarded.insert(sid.clone());
        }
    }
    Ok(guarded)
}
