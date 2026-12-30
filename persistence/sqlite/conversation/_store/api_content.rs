//! Compare against a specific user message before changing its provider-only content.
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use serde_json::Value;

pub fn set_latest_user_api_content(
    db: &mut Connection,
    sid: &str,
    content: &Value,
    api_content: &str,
) -> Result<usize> {
    write(db, sid, None, content, api_content)
}
pub fn set_message_api_content(
    db: &mut Connection,
    sid: &str,
    row_id: i64,
    content: &Value,
    api_content: &str,
) -> Result<usize> {
    if sid.is_empty() || row_id <= 0 {
        return Ok(0);
    }
    write(db, sid, Some(row_id), content, api_content)
}

fn write(
    db: &mut Connection,
    sid: &str,
    row_id: Option<i64>,
    content: &Value,
    api: &str,
) -> Result<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let row: Option<(i64, String)> = tx
        .query_row(
            "SELECT rowid, body FROM messages WHERE session_id=?1
        AND (?2 IS NULL OR rowid=?2) AND json_extract(body,'$.role')='user'
        AND COALESCE(json_extract(body,'$.active'),1)=1 ORDER BY rowid DESC LIMIT 1",
            params![sid, row_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((id, raw)) = row else {
        return Ok(0);
    };
    let mut message: Value =
        serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if &message["content"] != content {
        return Ok(0);
    }
    message["api_content"] = Value::from(api);
    let changed = tx.execute(
        "UPDATE messages SET body=? WHERE session_id=? AND rowid=? AND body=?",
        params![message.to_string(), sid, id, raw],
    )?;
    tx.commit()?;
    Ok(changed)
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn latest_uses_row_id_and_exact_writes_never_drift() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(
            r#"CREATE TABLE messages(session_id,seq,body);
INSERT INTO messages VALUES
('s',9,'{"role":"user","content":"same"}'),
('s',1,'{"role":"user","content":"same"}'),
('s',10,'{"role":"user","content":"same","active":false}'),
('s',11,'{"role":"assistant","content":"same"}');"#,
        )?;
        let content = Value::from("same");
        assert_eq!(
            set_latest_user_api_content(&mut db, "s", &content, "last")?,
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT rowid FROM messages WHERE json_extract(body,'$.api_content')='last'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            2
        );
        assert_eq!(
            set_message_api_content(&mut db, "s", 1, &content, "first")?,
            1
        );
        for (sid, id) in [("s", 0), ("s", 3), ("s", 4), ("other", 2)] {
            assert_eq!(
                set_message_api_content(&mut db, sid, id, &content, "wrong")?,
                0
            );
        }
        assert_eq!(
            set_message_api_content(&mut db, "s", 2, &Value::Null, "wrong")?,
            0
        );
        db.execute(
            "UPDATE messages SET body=json_set(body,'$.content','changed') WHERE rowid=2",
            [],
        )?;
        assert_eq!(
            set_latest_user_api_content(&mut db, "s", &content, "wrong")?,
            0
        );
        Ok(())
    }
}
