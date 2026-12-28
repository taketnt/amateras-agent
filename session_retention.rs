//! Soft archive for independent local sessions. No transcript or task is removed.
use crate::persistence::sqlite::conversation::sessions::connect;
use rusqlite::{params, TransactionBehavior};
use std::path::Path;

pub fn archive_sessions(path: &Path, days: u32, apply: bool) -> Result<Vec<String>, String> {
    if days == 0 {
        return Err("expected a positive age in days".into());
    }
    let mut db = connect(path, false)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let ids = {
        let mut q = tx
            .prepare(
                "SELECT id FROM sessions WHERE archived=0 AND phase='complete'
            AND updated_at < CAST(strftime('%s','now') AS INTEGER) - ?1
            ORDER BY id",
            )
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([i64::from(days) * 86400], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<String>>>()
            .map_err(|e| e.to_string())?
    };
    if apply {
        for id in &ids {
            tx.execute(
                "UPDATE sessions SET archived=1,revision=revision+1 WHERE id=?1",
                [id],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(ids)
}

pub fn unarchive_session(path: &Path, id: &str) -> Result<(), String> {
    let db = connect(path, false)?;
    let changed = db
        .execute(
            "UPDATE sessions SET archived=0,revision=revision+1,
        updated_at=CAST(strftime('%s','now') AS INTEGER) WHERE id=?1 AND archived=1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("archived session not found".into());
    }
    Ok(())
}
