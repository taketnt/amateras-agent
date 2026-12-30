//! Optional accelerator for pending silence holds on the JSON message store.
use rusqlite::{params, Connection, OptionalExtension, Result, Transaction};

pub const REPLY_HOLDS_TABLE: &str = "message_reply_holds";

pub fn create_reply_holds(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(r#"
        CREATE TABLE IF NOT EXISTS message_reply_holds(
            session_id TEXT NOT NULL,id INTEGER NOT NULL,PRIMARY KEY(session_id,id)
        ) WITHOUT ROWID;
        CREATE TRIGGER IF NOT EXISTS messages_reply_holds_insert AFTER INSERT ON messages
        WHEN instr(new.body,'"pending_silence_turn"')>0 BEGIN
            INSERT OR IGNORE INTO message_reply_holds VALUES(new.session_id,new.rowid);
        END;
        CREATE TRIGGER IF NOT EXISTS messages_reply_holds_update AFTER UPDATE OF body,session_id ON messages
        BEGIN
            DELETE FROM message_reply_holds WHERE session_id=old.session_id AND id=old.rowid;
            INSERT OR IGNORE INTO message_reply_holds SELECT new.session_id,new.rowid
                WHERE instr(new.body,'"pending_silence_turn"')>0;
        END;
        CREATE TRIGGER IF NOT EXISTS messages_reply_holds_delete AFTER DELETE ON messages BEGIN
            DELETE FROM message_reply_holds WHERE session_id=old.session_id AND id=old.rowid;
        END;
        INSERT INTO message_reply_holds SELECT '',(SELECT coalesce(max(rowid)+1,0) FROM messages)
        WHERE NOT EXISTS (SELECT 1 FROM message_reply_holds WHERE session_id='');
    "#)
}

pub fn covered_from(db: &Connection) -> Result<i64> {
    let installed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='message_reply_holds')",[],|r|r.get(0))?;
    if !installed {
        return Ok(i64::MAX);
    }
    Ok(db
        .query_row(
            "SELECT id FROM message_reply_holds WHERE session_id=''",
            [],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(i64::MAX))
}

/// Return candidate IDs in a single snapshot, including the not-yet-indexed prefix.
pub fn held_row_parts(tx: &Transaction<'_>, sid: &str) -> Result<Vec<i64>> {
    let floor = covered_from(tx)?;
    let sql = if floor == i64::MAX {
        "SELECT rowid FROM messages WHERE session_id=?1 AND rowid<?2 ORDER BY rowid"
    } else {
        "SELECT rowid FROM messages WHERE session_id=?1 AND rowid<?2
         UNION SELECT id FROM message_reply_holds WHERE session_id=?1 ORDER BY 1"
    };
    let mut q = tx.prepare(sql)?;
    let ids = q.query_map(params![sid, floor], |r| r.get(0))?;
    ids.collect()
}

/// One bounded descending step. The watermark and all matches commit together.
pub fn backfill_reply_holds(tx: &Transaction<'_>, batch: usize) -> Result<bool> {
    create_reply_holds(tx)?;
    let end = covered_from(tx)?;
    if end == 0 {
        return Ok(true);
    }
    let start:i64=tx.query_row("SELECT coalesce(min(id),0) FROM (SELECT rowid AS id FROM messages WHERE rowid<?1 ORDER BY rowid DESC LIMIT ?2)",
        params![end,batch.clamp(1,4096)],|r|r.get(0))?;
    tx.execute(r#"INSERT OR IGNORE INTO message_reply_holds
        SELECT session_id,rowid FROM messages WHERE rowid>=?1 AND rowid<?2 AND instr(body,'"pending_silence_turn"')>0"#,
        params![start,end])?;
    tx.execute(
        "UPDATE message_reply_holds SET id=?1 WHERE session_id='' AND id=?2",
        params![start, end],
    )?;
    Ok(start == 0)
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn backfill_and_trigger_updates_cover_old_and_new_rows() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch(r#"CREATE TABLE messages(session_id,body);
INSERT INTO messages VALUES('s','{}'),('s','{"display_metadata":{"pending_silence_turn":"old"}}');"#)?;
        assert_eq!(held_row_parts(&tx, "s")?, [1, 2]);
        assert!(!backfill_reply_holds(&tx, 1)?);
        tx.execute_batch(r#"INSERT INTO messages VALUES('s','{"display_metadata":{"pending_silence_turn":"new"}}');"#)?;
        assert_eq!(held_row_parts(&tx, "s")?, [1, 2, 3]);
        assert!(!backfill_reply_holds(&tx, 1)?);
        assert!(backfill_reply_holds(&tx, 1)?);
        assert_eq!(held_row_parts(&tx, "s")?, [2, 3]);
        tx.execute_batch("UPDATE messages SET body='{}' WHERE rowid=2; UPDATE messages SET session_id='b' WHERE rowid=3;")?;
        assert!(held_row_parts(&tx, "s")?.is_empty());
        assert_eq!(held_row_parts(&tx, "b")?, [3]);
        Ok(())
    }
}
