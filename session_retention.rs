//! Soft archive for independent local sessions. No transcript or task is removed.
use crate::persistence::sqlite::conversation::sessions::connect;
use crate::persistence::sqlite::housekeeping::{
    maintenance::list_idle_archive_candidates, state_meta,
};
use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::path::Path;

pub fn archive_sessions(path: &Path, days: u32, apply: bool) -> Result<Vec<String>, String> {
    if days == 0 {
        return Err("expected a positive age in days".into());
    }
    let mut db = connect(path, false)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let ids = archive(&tx, days, apply, false).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(ids)
}

pub fn unarchive_session(path: &Path, id: &str) -> Result<(), String> {
    let db = connect(path, false)?;
    let changed = db
        .execute(
            "UPDATE sessions SET archived=0,revision=revision+1,
        updated_at=CAST(strftime('%s','now') AS INTEGER) WHERE id=?1 AND archived IN (1,2)",
            params![id],
        )
        .map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("archived session not found".into());
    }
    Ok(())
}

fn archive(
    tx: &Transaction<'_>,
    days: u32,
    apply: bool,
    automatic: bool,
) -> rusqlite::Result<Vec<String>> {
    let ids = list_idle_archive_candidates(tx, days)?;
    if apply {
        let kind = if automatic { 2 } else { 1 };
        let mut update =
            tx.prepare("UPDATE sessions SET archived=?2,revision=revision+1 WHERE id=?1")?;
        for id in &ids {
            update.execute(params![id, kind])?;
        }
    }
    Ok(ids)
}

/// Return maintenance failures to the caller without failing the conversation.
pub fn run_auto_archive(path: &Path, idle_days: u32) -> Value {
    let result = (|| -> Result<Value, String> {
        if idle_days == 0 {
            return Err("expected a positive age in days".into());
        }
        let mut db = connect(path, false)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let now: i64 = tx
            .query_row("SELECT CAST(strftime('%s','now') AS INTEGER)", [], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())?;
        let last = state_meta::get(&tx, "last_auto_archive")
            .map_err(|e| e.to_string())?
            .and_then(|v| v.parse::<i64>().ok());
        if last.is_some_and(|t| t > 0 && now.saturating_sub(t) < 86400) {
            return Ok(json!({"skipped":true,"archived":0}));
        }
        let ids = archive(&tx, idle_days, true, true).map_err(|e| e.to_string())?;
        state_meta::set(&tx, "last_auto_archive", &now.to_string()).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(json!({"skipped":false,"archived":ids.len()}))
    })();
    result.unwrap_or_else(|e| json!({"skipped":false,"archived":0,"error":e}))
}

pub const AUTO_VACUUM_MIN_FREELIST_RATIO: f64 = 0.25;

crate::native::inputs::required! {
    Reference {
        path,
    }
    Result {
        vacuumed,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_deleted_ids ["deleted_ids"],
        set_sessions_dir ["sessions_dir"],
    }
    Result {
        set_closed ["closed"],
        set_error ["error"],
        set_freelist_ratio ["freelist_ratio"],
        set_pruned ["pruned"],
        set_reaped_open_empty ["reaped_open_empty"],
        set_skipped ["skipped"] => true,
        set_vacuum_skipped_holders ["vacuum_skipped_holders"],
        set_vacuumed ["vacuumed"] => true,
    }
}
