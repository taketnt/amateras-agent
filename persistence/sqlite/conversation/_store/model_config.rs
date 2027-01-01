use super::sql_common::{sql_session_last_active, CONTINUATION_EDGE};
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use serde_json::{Map, Value};

pub fn compression_tip_on(db: &Connection, sid: &str) -> Result<String> {
    let mut stmt = db.prepare(&format!("SELECT c.id FROM sessions p JOIN sessions c ON c.parent_session_id=p.id
        WHERE p.id=? AND {CONTINUATION_EDGE}
        ORDER BY CASE WHEN c.end_reason='compression' THEN 0 WHEN c.ended_at IS NULL THEN 1 ELSE 2 END,
        {} DESC,c.started_at DESC,c.id DESC LIMIT 1",sql_session_last_active("c")))?;
    let mut current = sid.to_owned();
    let mut seen = std::collections::HashSet::new();
    while seen.insert(current.clone()) {
        let next: Option<String> = stmt.query_row([&current], |r| r.get(0)).optional()?;
        match next {
            Some(n) if !seen.contains(&n) => current = n,
            _ => break,
        }
    }
    Ok(current)
}

pub fn update_conversation_model_config_value(
    db: &mut Connection,
    sid: &str,
    key: &str,
    update: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Result<Option<String>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let tip = compression_tip_on(&tx, sid)?;
    let config = tx
        .query_row(
            "SELECT model_config FROM sessions WHERE id=?",
            [&tip],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?;
    let Some(raw) = config else {
        return Ok(None);
    };
    let mut obj: Map<String, Value> = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if let Some(v) = update(obj.get(key)).filter(|v| !v.is_null()) {
        obj.insert(key.into(), v);
    } else {
        obj.remove(key);
    }
    tx.execute(
        "UPDATE sessions SET model_config=? WHERE id=?",
        params![Value::Object(obj).to_string(), tip],
    )?;
    tx.commit()?;
    Ok(Some(tip))
}
fn ids(db: &Connection, key: &str, limit: i64, recent: bool) -> Result<Vec<String>> {
    let mut stmt = db.prepare("SELECT s.id FROM sessions s WHERE (?1=0 OR COALESCE(end_reason,'')!='compression')
        AND EXISTS(SELECT 1 FROM json_each(CASE WHEN json_valid(s.model_config) THEN s.model_config ELSE '{}' END)
            WHERE key=?2 AND type!='null') ORDER BY started_at DESC LIMIT ?3")?;
    let rows = stmt.query_map(params![recent, key, limit], |r| r.get(0))?;
    rows.collect()
}
pub fn session_ids_with_model_config_key(db: &Connection, key: &str) -> Result<Vec<String>> {
    ids(db, key, -1, false)
}
pub fn recent_model_config_key_ids(db: &Connection, key: &str, limit: i64) -> Result<Vec<String>> {
    if limit <= 0 {
        Ok(vec![])
    } else {
        ids(db, key, limit, true)
    }
}

crate::native::inputs::required! {
    Row {
        id,
    }
}
