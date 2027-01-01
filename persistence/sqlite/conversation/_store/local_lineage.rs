use super::{local_migration::legacy_lineage_root, sql_common::CONTINUATION_EDGE};
use crate::persistence::authority::bindings::local_session_id;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::collections::HashSet;

fn tip(db: &Connection, parent: &str) -> rusqlite::Result<Option<String>> {
    let mut q=db.prepare(&format!("SELECT c.id FROM sessions p JOIN sessions c ON p.id=c.parent_session_id WHERE p.id=?1 AND {CONTINUATION_EDGE} LIMIT 2"))?;
    let mut rows = q.query([parent])?;
    let first = rows.next()?.map(|r| r.get(0)).transpose()?;
    if rows.next()?.is_some() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(first)
}
pub fn validate_local_lineage(db: &Connection, receipt: &Value) -> Result<String, &'static str> {
    let invalid = "storage_unavailable";
    let root = legacy_lineage_root(db, receipt)?;
    if receipt.get("legacy_session_id").is_none()
        && local_session_id(
            receipt["profile_id"].as_str().ok_or(invalid)?,
            receipt["principal_id"].as_str().ok_or(invalid)?,
            receipt["request_id"].as_str().ok_or(invalid)?,
        )
        .0 != root
    {
        return Err(invalid);
    }
    let mut seen = HashSet::new();
    let mut last = root;
    seen.insert(root);
    if let Some(list) = receipt.get("lineage") {
        let ids = list.as_array().ok_or(invalid)?;
        if ids.first().and_then(Value::as_str) != Some(root) {
            return Err(invalid);
        }
        for item in &ids[1..] {
            let id = item.as_str().filter(|s| !s.is_empty()).ok_or(invalid)?;
            if !seen.insert(id) {
                return Err(invalid);
            }
            let (reason,config):(Option<String>,Option<String>)=db.query_row("SELECT p.end_reason,c.model_config FROM sessions p JOIN sessions c ON c.parent_session_id=p.id WHERE p.id=? AND c.id=?",params![last,id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|_|invalid)?.ok_or(invalid)?;
            if reason.as_deref() == Some("session_reset") {
                let cfg: Value =
                    serde_json::from_str(&config.ok_or(invalid)?).map_err(|_| invalid)?;
                if cfg["_reset_from"] != last {
                    return Err(invalid);
                }
            } else if reason.as_deref() != Some("compression")
                || tip(db, last).map_err(|_| invalid)?.as_deref() != Some(id)
            {
                return Err(invalid);
            }
            last = id;
        }
    }
    if receipt["entry"]["session_id"] != last || tip(db, last).map_err(|_| invalid)?.is_some() {
        return Err(invalid);
    }
    Ok(last.to_owned())
}

crate::native::inputs::required! {
    Child {
        model_config,
        parent_session_id,
    }
    Parent {
        chat_id,
        end_reason,
        session_key,
        user_id,
    }
    Receipt {
        entry,
        principal_id,
        profile_id,
        request_id,
        route,
        session_id,
    }
    Routed {
        session_id,
    }
    Tip {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Receipt {
        legacy_session_id ["legacy_session_id"],
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_entry ["entry"],
        set_lineage ["lineage"],
    }
}
