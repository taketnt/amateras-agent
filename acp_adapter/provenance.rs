//! ACP metadata retains the upstream wire field names.
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashSet;

fn get_row(db: &Connection, id: &str) -> Option<(Option<String>, bool)> {
    db.query_row(
        "SELECT parent_session_id,end_reason FROM sessions WHERE id=?1",
        [id],
        |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<String>>(1)?.as_deref() == Some("compression"),
            ))
        },
    )
    .ok()
}

pub fn build_session_provenance(db: &Connection, acp: &str, current: &str) -> Option<Value> {
    let (parent, _) = get_row(db, current)?;
    let mut seen = HashSet::from([current.to_owned()]);
    let mut root = current.to_owned();
    let mut cursor = parent.clone();
    let mut depth = 0;
    let mut continuation = false;
    for i in 0..100 {
        let Some(id) = cursor.take() else {
            break;
        };
        if id.is_empty() || !seen.insert(id.clone()) {
            break;
        }
        let Some((next, compressed)) = get_row(db, &id) else {
            break;
        };
        if i == 0 {
            continuation = compressed;
        }
        if compressed {
            depth += 1;
        }
        root = id;
        cursor = next;
    }
    Some(json!({"acpSessionId":acp, "currentHermesSessionId":current,
        "rootHermesSessionId":root,"parentHermesSessionId":parent,
        "sessionKind":if continuation {"continuation"} else {"root"}, "compressionDepth":depth}))
}
pub fn session_provenance_meta(db: &Connection, acp: &str, current: &str) -> Option<Value> {
    let provenance = build_session_provenance(db, acp, current)?;
    Some(json!({"hermes":{"sessionProvenance":provenance}}))
}

pub const MAX_WALK: usize = 100;
