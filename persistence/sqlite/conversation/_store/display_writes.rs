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
    if !row.is_object() || row["active"] == false || row["active"] == 0 {
        return Ok(0);
    }
    if let Some(text) = kind {
        row["display_kind"] = text.into();
    }
    if let Some(values) = patch {
        if row["display_metadata"].is_null() {
            row["display_metadata"] = serde_json::json!({});
        }
        let map = row["display_metadata"]
            .as_object_mut()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        for (k, v) in values {
            if v.is_null() {
                map.remove(k);
            } else {
                map.insert(k.clone(), v.clone());
            }
        }
    }
    tx.execute(
        "UPDATE messages SET body=?1 WHERE session_id=?2 AND rowid=?3 AND body=?4",
        params![row.to_string(), sid, row_id, raw],
    )
}
