//! Optional index. Reads also scan all unindexed rows. Triggers only update integer
//! coverage bounds so older SQLite builds can keep trusted_schema disabled.
use super::sql_common::placeholders;
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use std::time::{Duration, Instant};
pub const RARE_ROWS_TABLE: &str = "message_rare_rows";
pub const TODO: &str = "todo";
pub const ABSORBED: &str = "absorbed";
pub const USER: &str = "user";
const KINDS:[(&str,&str);3]=[
    (TODO,"json_extract(body,'$.tool_name') IN ('todo_list','todo')"),
    (ABSORBED,"COALESCE(json_extract(body,'$._absorbed_message_uids'),json_extract(body,'$.absorbed_message_uids')) IS NOT NULL"),
    (USER,"json_extract(body,'$.role')='user'")
];
pub fn covered_from(db: &Connection) -> Result<i64> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [RARE_ROWS_TABLE],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok(i64::MAX);
    }
    Ok(db
        .query_row(
            "SELECT id FROM message_rare_rows WHERE session_id='' AND kind=''",
            [],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(i64::MAX))
}
pub fn create_rare_rows(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS message_rare_rows(session_id TEXT NOT NULL,kind TEXT NOT NULL,
        id INTEGER NOT NULL,PRIMARY KEY(session_id,kind,id)) WITHOUT ROWID;
        CREATE TRIGGER IF NOT EXISTS messages_rare_rows_insert AFTER INSERT ON messages BEGIN
            UPDATE message_rare_rows SET id=MAX(id,new.rowid+1) WHERE session_id='' AND kind=''; END;
        CREATE TRIGGER IF NOT EXISTS messages_rare_rows_update AFTER UPDATE ON messages BEGIN
            DELETE FROM message_rare_rows WHERE session_id=old.session_id AND id=old.rowid AND kind!='';
            UPDATE message_rare_rows SET id=MAX(id,new.rowid+1) WHERE session_id='' AND kind=''; END;
        CREATE TRIGGER IF NOT EXISTS messages_rare_rows_delete AFTER DELETE ON messages BEGIN
            DELETE FROM message_rare_rows WHERE session_id=old.session_id AND id=old.rowid AND kind!=''; END;
        INSERT INTO message_rare_rows SELECT '','',(SELECT COALESCE(MAX(rowid)+1,0) FROM messages)
            WHERE NOT EXISTS(SELECT 1 FROM message_rare_rows WHERE session_id='' AND kind='');")
}
/// Execute the returned statement in the same read snapshot. Callers recheck their predicates.
pub fn rare_ids_sql(
    db: &Connection,
    ids: &[String],
    kinds: &[&str],
) -> Result<(String, Vec<String>)> {
    if ids.is_empty() || kinds.is_empty() {
        return Ok(("SELECT rowid FROM messages WHERE 0".into(), vec![]));
    }
    let mut checks = Vec::new();
    let mut names = Vec::new();
    for kind in kinds {
        let &(key, expr) = KINDS
            .iter()
            .find(|(k, _)| k == kind)
            .ok_or(rusqlite::Error::InvalidQuery)?;
        checks.push(expr);
        names.push(format!("'{key}'"));
    }
    let bound = covered_from(db)?;
    let args = placeholders(ids.len());
    let listed = format!(
        "SELECT id FROM message_rare_rows WHERE session_id IN ({args}) AND kind IN ({})",
        names.join(",")
    );
    if bound == 0 {
        return Ok((listed, ids.to_vec()));
    }
    let rest = format!(
        "SELECT rowid AS id FROM messages WHERE session_id IN ({args}) AND rowid<{bound} AND ({})",
        checks.join(" OR ")
    );
    if bound == i64::MAX {
        return Ok((rest, ids.to_vec()));
    }
    Ok((
        format!("{listed} UNION {rest}"),
        ids.iter().chain(ids).cloned().collect(),
    ))
}
pub fn backfill_rare_rows(db: &mut Connection, budget: Duration) -> Result<i64> {
    let start = Instant::now();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    create_rare_rows(&tx)?;
    tx.commit()?;
    while start.elapsed() < budget {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let high = covered_from(&tx)?;
        if high <= 0 || high == i64::MAX {
            return Ok(high);
        }
        let low = (high - 2000).max(0);
        for (kind, expr) in KINDS {
            tx.execute(&format!("INSERT OR IGNORE INTO message_rare_rows SELECT session_id,?1,rowid FROM messages
                WHERE rowid>=?2 AND rowid<?3 AND CASE WHEN json_valid(body) THEN {expr} ELSE 0 END"),params![kind,low,high])?;
        }
        tx.execute(
            "UPDATE message_rare_rows SET id=? WHERE session_id='' AND kind=''",
            [low],
        )?;
        tx.commit()?;
    }
    covered_from(db)
}

pub const BACKFILL_STEP_S: f64 = 5.0;
