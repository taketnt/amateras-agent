//! Preserve occurrence timestamps across compaction and rotation.
use super::uid_projection::{active, flag, id, stored_rows, uid, visible};
use rusqlite::{params, Connection, Result, Transaction};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

fn stamped(row: &Value) -> bool {
    let t = &row["timestamp"];
    t.as_f64()
        .or_else(|| t.as_str()?.parse::<f64>().ok())
        .is_some_and(|x| x.is_finite())
}

pub fn carry_uid_timestamps(
    db: &Connection,
    parent: &str,
    messages: &mut [Value],
    exclude: &HashSet<i64>,
    replacements: &HashMap<i64, i64>,
) -> Result<HashSet<i64>> {
    let mut donors: HashMap<String, BTreeMap<i64, Value>> = HashMap::new();
    for row in stored_rows(db, parent)? {
        if let (Some(r), Some(u)) = (id(&row), uid(&row)) {
            if active(&row) && !exclude.contains(&r) {
                donors
                    .entry(u.into())
                    .or_default()
                    .insert(r, row["timestamp"].clone());
            }
        }
    }
    let mut used = HashSet::new();
    let mut indexes: Vec<_> = (0..messages.len()).collect();
    indexes.sort_by_key(|i| messages[*i]["_row_id"].is_null());
    for i in indexes {
        let msg = &mut messages[i];
        let Some(pool) = uid(msg).and_then(|u| donors.get_mut(u)) else {
            continue;
        };
        let donor = match msg["_row_id"].as_i64() {
            Some(r) => *replacements.get(&r).unwrap_or(&r),
            None => match pool.keys().next() {
                Some(r) => *r,
                None => continue,
            },
        };
        if let Some(stamp) = pool.remove(&donor) {
            used.insert(donor);
            if !stamp.is_null() && !stamped(msg) {
                msg["timestamp"] = stamp;
            }
        }
    }
    Ok(used)
}

fn identity(row: &Value) -> String {
    json!([
        row["role"],
        row["content"],
        row["tool_call_id"],
        row["tool_calls"],
        row["tool_name"]
    ])
    .to_string()
}

pub fn carry_parent_timestamps(
    db: &Connection,
    parent: &str,
    messages: &mut [Value],
) -> Result<()> {
    let used = carry_uid_timestamps(db, parent, messages, &HashSet::new(), &HashMap::new())?;
    let mut queues: HashMap<String, VecDeque<Value>> = HashMap::new();
    for row in stored_rows(db, parent)? {
        if active(&row) && !id(&row).is_some_and(|r| used.contains(&r)) {
            queues
                .entry(identity(&row))
                .or_default()
                .push_back(row["timestamp"].clone());
        }
    }
    for msg in messages {
        if uid(msg).is_none() && !stamped(msg) {
            if let Some(t) = queues.get_mut(&identity(msg)).and_then(VecDeque::pop_front) {
                msg["timestamp"] = t;
            }
        }
    }
    Ok(())
}

fn version(v: &Value) -> Value {
    let mut row = v.clone();
    if let Some(m) = row.as_object_mut() {
        for key in [
            "session_id",
            "_row_id",
            "message_uid",
            "_db_persisted",
            "display_order",
            "active",
            "compacted",
        ] {
            m.remove(key);
        }
    }
    row
}

pub fn recover_legacy_carry_uids(
    db: &Connection,
    sid: &str,
    messages: &mut [Value],
    watermark: Option<i64>,
) -> Result<()> {
    let mut seen: HashSet<String> = messages.iter().filter_map(uid).map(str::to_owned).collect();
    let donors: HashMap<_, _> = stored_rows(db, sid)?
        .into_iter()
        .filter(active)
        .filter_map(|row| Some((id(&row)?, row)))
        .collect();
    for msg in messages {
        let Some(r) = msg["_row_id"].as_i64() else {
            continue;
        };
        if uid(msg).is_some()
            || flag(&msg["_compressed_summary"])
            || watermark.is_some_and(|w| r > w)
        {
            continue;
        }
        let Some(row) = donors.get(&r) else {
            continue;
        };
        if let Some(u) = uid(row) {
            if !seen.contains(u) && version(row) == version(msg) {
                seen.insert(u.into());
                msg["message_uid"] = u.into();
            }
        }
    }
    Ok(())
}

pub fn snapshot_display_links(db: &Connection, sid: &str) -> Result<HashMap<i64, Vec<i64>>> {
    let rows = stored_rows(db, sid)?;
    let live: HashSet<_> = rows.iter().filter(|r| visible(r)).filter_map(id).collect();
    let mut links: HashMap<i64, Vec<i64>> = HashMap::new();
    for row in rows {
        if active(&row) || !visible(&row) {
            continue;
        }
        if let (Some(r), Some(target)) = (id(&row), row["display_order"].as_i64()) {
            if target > r && live.contains(&target) {
                links.entry(target).or_default().push(r);
            }
        }
    }
    Ok(links)
}

/// Only link a uniquely matching legacy row covered by this compaction.
pub fn legacy_display_copies(
    db: &Connection,
    sid: &str,
    messages: &[Value],
    watermark: Option<i64>,
    covered: &HashSet<i64>,
) -> Result<Vec<(i64, usize)>> {
    let rows = stored_rows(db, sid)?;
    let mut claimed = HashSet::new();
    let mut out = Vec::new();
    for (index, msg) in messages.iter().enumerate() {
        if uid(msg).is_some()
            || !msg["_row_id"].is_null()
            || flag(&msg["_compressed_summary"])
            || !stamped(msg)
            || !matches!(msg["role"].as_str(), Some("assistant" | "user"))
        {
            continue;
        }
        let mut candidates = rows.iter().filter(|r| {
            active(r) && !flag(&r["_compressed_summary"]) && version(r) == version(msg)
        });
        let Some(row) = candidates.next() else {
            continue;
        };
        if candidates.next().is_some() {
            continue;
        }
        if let Some(u) = uid(row) {
            if rows
                .iter()
                .filter(|r| active(r) && uid(r) == Some(u))
                .count()
                != 1
            {
                continue;
            }
        }
        if let Some(r) = id(row) {
            if covered.contains(&r) && watermark.is_none_or(|w| r <= w) && claimed.insert(r) {
                out.push((r, index));
            }
        }
    }
    Ok(out)
}

pub fn link_legacy_display_copies(
    tx: &Transaction<'_>,
    sid: &str,
    links: &HashMap<i64, Vec<i64>>,
    copies: &[(i64, usize)],
    messages: &[Value],
) -> Result<()> {
    for &(old, i) in copies {
        let target = messages
            .get(i)
            .and_then(id)
            .ok_or(rusqlite::Error::InvalidQuery)?;
        if target<=old || !tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND rowid=?2
            AND (coalesce(json_extract(body,'$.active'),1)=1 OR json_extract(body,'$.compacted')=1))",params![sid,target],|r|r.get::<_,bool>(0))? {
            return Err(rusqlite::Error::InvalidQuery);
        }
        for origin in links
            .get(&old)
            .into_iter()
            .flatten()
            .copied()
            .chain([old, target])
        {
            tx.execute("UPDATE messages SET body=json_set(body,'$.display_order',?3) WHERE session_id=?1 AND rowid=?2",
                params![sid,origin,target])?;
        }
    }
    Ok(())
}

crate::native::inputs::fields! {
    Msg {
        compressed_summary ["_compressed_summary"],
        content,
        row_id ["_row_id"],
        timestamp,
        tool_call_id,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        row_id ["_row_id"],
    }
}

crate::native::inputs::required! {
    Data {
        content,
        display_identity,
        display_kind,
    }
    Row {
        content,
        id,
        message_uid,
        role,
        timestamp,
        tool_call_id,
        tool_calls,
        tool_name,
    }
}

crate::native::inputs::assign! {
    Msg {
        set_message_uid ["message_uid"],
        set_timestamp ["timestamp"],
    }
}

crate::native::inputs::checks! {
    Item {
        row_id_is_null ["_row_id"] eq => null,
    }
    Msg {
        row_id_is_not_null ["_row_id"] ne => null,
    }
}
