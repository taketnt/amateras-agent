//! Recompute display identities inside the caller's write transaction.
use super::{
    compaction_display::absorbed,
    identity::stable_tool_key,
    uid_projection::{active, flag, id, stored_rows, uid, visible},
};
use rusqlite::{params, Connection, Result, Transaction};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub struct DisplayCheck {
    pub upto: i64,
    pub suspects: Vec<i64>,
}

pub fn display_identity(r: &Value) -> String {
    let content = if r["display_kind"] == "steer" && !r["api_content"].is_null() {
        &r["api_content"]
    } else {
        &r["content"]
    };
    let key = stable_tool_key(r).unwrap_or_else(|| {
        json!([
            r["role"],
            content,
            r["timestamp"],
            r["tool_call_id"],
            r["tool_calls"],
            r["tool_name"]
        ])
    });
    format!("{:x}", Sha256::digest(key.to_string().as_bytes()))
}

pub fn check_display_keys(db: &Connection, sid: &str) -> Result<Option<DisplayCheck>> {
    let mut check = DisplayCheck {
        upto: 0,
        suspects: vec![],
    };
    for row in stored_rows(db, sid)? {
        if !visible(&row) && row["display_kind"] != "steer" {
            continue;
        }
        let k = id(&row).ok_or(rusqlite::Error::InvalidQuery)?;
        check.upto = check.upto.max(k);
        if !absorbed(&row).is_empty() || row["display_identity"] != display_identity(&row) {
            check.suspects.push(k);
            if check.suspects.len() > 2000 {
                return Ok(None);
            }
        }
    }
    Ok(Some(check))
}

pub(crate) fn fold(rows: &mut [Value]) {
    let mut counts = HashMap::new();
    for r in rows.iter().filter(|r| active(r)) {
        if let Some(u) = uid(r) {
            *counts.entry(u.to_owned()).or_insert(0usize) += 1;
        }
    }
    let mut first = HashMap::new();
    let mut identities: HashMap<String, String> = HashMap::new();
    let mut slots = HashMap::new();
    let mut owners = HashMap::new();
    for r in rows {
        let Some(k) = id(r) else {
            continue;
        };
        if !visible(r) {
            if r["display_kind"] == "steer" {
                r["display_identity"] = display_identity(r).into();
            }
            continue;
        }
        let mut key = display_identity(r);
        let user = uid(r).map(str::to_owned);
        let replay = r["display_metadata"]["compaction_inflight_task_restatement"] == true
            || r["content"]
                .as_str()
                .is_some_and(|s| s.contains("[STILL IN PROGRESS"));
        if let Some(u) = &user {
            let prior = if replay {
                absorbed(r)
                    .into_iter()
                    .find_map(|v| identities.get(&v).cloned())
            } else {
                None
            };
            if let Some(identity) = prior.or_else(|| {
                (flag(&r["_compressed_summary"]) || replay)
                    .then(|| identities.get(u).cloned())
                    .flatten()
            }) {
                key = identity;
            } else if !flag(&r["_compressed_summary"]) {
                identities.entry(u.clone()).or_insert_with(|| key.clone());
            }
        }
        if !active(r) && r["display_order"].as_i64().is_some_and(|v| v > k) {
            continue;
        }
        let kept = if r["display_identity"] == key {
            r["display_order"].as_i64().unwrap_or(k)
        } else {
            k
        };
        let mut slot = *first.entry(key.clone()).or_insert(kept);
        if let Some(u) = user {
            if owners.get(&slot).is_some_and(|owner: &String| owner != &u) && !replay {
                slot = k;
            }
            slot = *slots.entry((u.clone(), key.clone())).or_insert(slot);
            owners.entry(slot).or_insert_with(|| u.clone());
            if active(r) && counts.get(&u).copied().unwrap_or(0) > 1 {
                slot = k;
            }
        } else {
            slot = k;
        }
        r["display_order"] = slot.into();
        r["display_identity"] = key.into();
    }
}

pub fn reconcile_display_orders(
    tx: &Transaction<'_>,
    sid: &str,
    _check: Option<&DisplayCheck>,
) -> Result<usize> {
    let mut rows = stored_rows(tx, sid)?;
    fold(&mut rows);
    let mut changes = 0;
    for r in rows {
        let Some(identity) = r["display_identity"].as_str() else {
            continue;
        };
        changes+=tx.execute("UPDATE messages SET body=json_set(body,'$.display_order',?3,'$.display_identity',?4)
            WHERE session_id=?1 AND rowid=?2 AND (json_extract(body,'$.display_order') IS NOT ?3 OR json_extract(body,'$.display_identity') IS NOT ?4)",
            params![sid,id(&r),r["display_order"].as_i64(),identity])?;
    }
    Ok(changes)
}

pub const MAX_REKEYED: usize = 2000;
pub const CHECK_PAGE_BYTES: usize = 1 << 20;

crate::native::inputs::required! {
    Row {
        absorbed_message_uids,
        active,
        compacted,
        display_identity,
        display_order,
        id,
        message_uid,
        timestamp,
    }
}

crate::native::inputs::assign! {
    Row {
        set_timestamp ["timestamp"],
    }
}
