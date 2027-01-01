use crate::session_rules::media::{
    admission_media_references, hosted_document_references, retirement_candidates_in_text,
};
use rusqlite::{params, Transaction};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;

pub const PREFIX: &str = "gateway.media.retired.v1.";
pub const SPILLOVER_PREFIX: &str = "gateway.spillover.retired.v1.";

pub fn retire_media(
    tx: &Transaction<'_>,
    payload: &Value,
    request_id: &str,
    media_root: Option<&Path>,
) -> rusqlite::Result<usize> {
    let mut refs = admission_media_references(payload);
    if let Some(root) = media_root {
        refs.extend(hosted_document_references(request_id, payload, root));
    }
    refs.extend(
        payload["api_turn_v1"]["media"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned(),
    );
    let mut count = 0;
    for item in refs {
        let path = item["path"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let key = format!("{PREFIX}{:x}", Sha256::digest(path.as_bytes()));
        count += tx.execute(
            "INSERT OR IGNORE INTO state_meta(key,value) VALUES(?1,?2)",
            params![key, item.to_string()],
        )?;
    }
    Ok(count)
}

pub fn retire_spillover(tx: &Transaction<'_>, sessions: &[String]) -> rusqlite::Result<usize> {
    let mut read=tx.prepare("SELECT body FROM messages WHERE session_id=? AND (instr(body,'spillover')>0 OR instr(body,'cache/pruned/')>0)")?;
    let mut insert = tx.prepare("INSERT OR IGNORE INTO state_meta(key,value) VALUES(?1,?2)")?;
    let mut count = 0;
    for sid in sessions {
        let mut rows = read.query([sid])?;
        while let Some(row) = rows.next()? {
            let body: Value = serde_json::from_str(&row.get::<_, String>(0)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            let fields = [
                body["content"].as_str().unwrap_or_default(),
                body["api_content"].as_str().unwrap_or_default(),
            ];
            for name in retirement_candidates_in_text(&fields) {
                count += insert.execute(params![
                    format!("{SPILLOVER_PREFIX}{name}"),
                    Value::String(name).to_string()
                ])?;
            }
        }
    }
    Ok(count)
}

crate::native::inputs::required! {
    Reference {
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Payload {
        api_turn_v1 => {},
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn candidates_are_distinct_and_scoped_to_deleted_sessions() -> rusqlite::Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch(r#"CREATE TABLE state_meta(key PRIMARY KEY,value);
CREATE TABLE messages(session_id,body);
INSERT INTO messages VALUES ('a','{"content":"cache/spillover/first","api_content":"cache/pruned/second"}'),
('b','{"content":"cache/spillover/other"}');"#)?;
        let payload = serde_json::json!({"native_text_v1":{"media":[{"path":"a"}]},"api_turn_v1":{"media":[{"path":"a"},{"path":"b"}]}});
        assert_eq!(retire_media(&tx, &payload, "", None)?, 2);
        assert_eq!(retire_media(&tx, &payload, "", None)?, 0);
        assert_eq!(retire_spillover(&tx, &["a".into()])?, 2);
        assert_eq!(retire_spillover(&tx, &["a".into()])?, 0);
        for name in ["first", "cache/pruned/second"] {
            assert_eq!(
                tx.query_row(
                    "SELECT value FROM state_meta WHERE key=?",
                    [format!("{SPILLOVER_PREFIX}{name}")],
                    |r| r.get::<_, String>(0)
                )?,
                Value::from(name).to_string()
            );
        }
        Ok(())
    }
}
