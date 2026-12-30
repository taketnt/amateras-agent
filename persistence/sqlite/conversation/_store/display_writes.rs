use rusqlite::{params, OptionalExtension, Result, Transaction};
use serde_json::Value;

pub fn merge_message_display_metadata(
    tx: &Transaction<'_>,
    sid: &str,
    row_id: i64,
    kind: Option<&str>,
    metadata: Option<&Value>,
) -> Result<usize> {
    let kind = kind.filter(|s| !s.is_empty());
    let patch = metadata
        .and_then(Value::as_object)
        .filter(|map| !map.is_empty());
    if sid.is_empty() || row_id <= 0 || (kind.is_none() && patch.is_none()) {
        return Ok(0);
    }
    let Some(raw) = tx
        .query_row(
            "SELECT body FROM messages WHERE session_id=?1 AND rowid=?2",
            params![sid, row_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(0);
    };
    let mut row: Value = serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if !row.is_object() || !super::uid_projection::active(&row) {
        return Ok(0);
    }
    if let Some(text) = kind {
        row["display_kind"] = text.into();
    }
    if let Some(values) = patch {
        let merged: String = tx.query_row(
            "SELECT json_patch(?1,?2)",
            params![
                row["display_metadata"].to_string(),
                serde_json::to_string(values).map_err(|_| rusqlite::Error::InvalidQuery)?
            ],
            |r| r.get(0),
        )?;
        row["display_metadata"] =
            serde_json::from_str(&merged).map_err(|_| rusqlite::Error::InvalidQuery)?;
    }
    tx.execute(
        "UPDATE messages SET body=?1 WHERE session_id=?2 AND rowid=?3 AND body=?4",
        params![row.to_string(), sid, row_id, raw],
    )
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn nested_patch_keeps_siblings_and_only_updates_active_target() -> Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch(r#"CREATE TABLE messages(session_id,body);
INSERT INTO messages VALUES('s','{"display_kind":"text","display_metadata":{"reply":{"keep":1,"clear":2},"reaction":"+"}}'),('s','{"active":0}');"#)?;
        let patch = serde_json::json!({"reply":{"clear":null,"new":3}});
        for _ in 0..2 {
            assert_eq!(
                merge_message_display_metadata(&tx, "s", 1, None, Some(&patch))?,
                1
            );
        }
        let raw: String =
            tx.query_row("SELECT body FROM messages WHERE rowid=1", [], |r| r.get(0))?;
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap(),
            serde_json::json!({"display_kind":"text","display_metadata":{"reply":{"keep":1,"new":3},"reaction":"+"}})
        );
        for (sid, id) in [("other", 1), ("s", 2), ("s", 0)] {
            assert_eq!(
                merge_message_display_metadata(&tx, sid, id, Some("changed"), None)?,
                0
            );
        }
        Ok(())
    }
}
