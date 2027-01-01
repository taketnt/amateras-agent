//! Preserve original text and visible assistant replies across compression.
use super::identity::{uid_list, ABSORBED_MESSAGE_UIDS};
use super::uid_projection::{active, flag, id, stored_rows, uid, visible};
use rusqlite::{params, Connection, Result, Transaction};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub fn carried_text(
    db: &Connection,
    sid: &str,
    messages: &[Value],
) -> Result<HashMap<String, Value>> {
    let wanted: HashSet<_> = messages
        .iter()
        .filter(|m| {
            matches!(m["role"].as_str(), Some("assistant" | "user")) && m["content"].is_string()
        })
        .filter_map(uid)
        .collect();
    let mut found = HashMap::new();
    if !wanted.is_empty() {
        for r in stored_rows(db, sid)? {
            if active(&r)
                && !flag(&r["_compressed_summary"])
                && r["tool_calls"].is_null()
                && r["content"].is_string()
            {
                if let Some(u) = uid(&r).filter(|u| wanted.contains(*u)) {
                    found.insert(u.to_owned(), r);
                }
            }
        }
    }
    Ok(found)
}

pub fn durable_copy(msg: &Value, originals: &HashMap<String, Value>, timestamp: f64) -> Value {
    let mut copy = msg.clone();
    if let Some(r) = uid(msg).and_then(|u| originals.get(u)) {
        if r["role"] == msg["role"]
            && r["timestamp"].as_f64() == Some(timestamp)
            && r["display_kind"] == msg["display_kind"]
            && msg["display_kind"] != "steer"
            && !flag(&msg["_compressed_summary"])
            && msg["tool_calls"].is_null()
            && r["content"]
                .as_str()
                .is_some_and(|s| Some(s.trim()) == msg["content"].as_str())
        {
            copy["content"] = r["content"].clone();
        }
    }
    copy
}

pub(crate) fn absorbed(r: &Value) -> Vec<String> {
    uid_list(
        r.get(ABSORBED_MESSAGE_UIDS)
            .unwrap_or(&r["absorbed_message_uids"]),
    )
}
fn reply_uids(r: &Value) -> Vec<String> {
    uid(r)
        .into_iter()
        .map(str::to_string)
        .chain(absorbed(r))
        .collect()
}
fn model_join(r: &Value) -> bool {
    flag(&r["display_metadata"]["model_only"]) && reply_uids(r).len() > 1
}
fn plain(r: &Value) -> bool {
    r["role"] == "assistant"
        && !flag(&r["_compressed_summary"])
        && (r["tool_calls"].is_null() || r["tool_calls"].as_array().is_some_and(Vec::is_empty))
}
fn matches_repaired(join: &Value, parts: &[&Value]) -> bool {
    let all: Vec<_> = parts.iter().flat_map(|r| reply_uids(r)).collect();
    if all != reply_uids(join) || all.iter().collect::<HashSet<_>>().len() != all.len() {
        return false;
    }
    let text: Option<Vec<_>> = parts
        .iter()
        .map(|r| {
            r["content"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .collect();
    text.is_some_and(|t| join["content"] == t.join("\n"))
}
fn archived(join: &Value, rows: &[Value]) -> Vec<i64> {
    let wanted = reply_uids(join);
    let parts: Vec<_> = rows
        .iter()
        .filter(|r| {
            plain(r)
                && !active(r)
                && visible(r)
                && !model_join(r)
                && uid(r).is_some_and(|u| wanted.iter().any(|v| v == u))
        })
        .collect();
    if parts.len() > 1 && matches_repaired(join, &parts) {
        parts.into_iter().filter_map(id).collect()
    } else {
        vec![]
    }
}

pub fn joined_replies(db: &Connection, sid: &str) -> Result<HashMap<i64, Vec<i64>>> {
    Ok(joined_rows(&stored_rows(db, sid)?))
}

/// Reuse the transaction's physical row set when a branch also needs the
/// archived originals. Never infer a join from a UID alone.
pub(crate) fn joined_rows(rows: &[Value]) -> HashMap<i64, Vec<i64>> {
    let mut joins = HashMap::new();
    for join in rows
        .iter()
        .filter(|r| active(r) && plain(r) && model_join(r))
    {
        let ids = archived(join, rows);
        if let Some(k) = id(join).filter(|_| !ids.is_empty()) {
            joins.insert(k, ids);
        }
    }
    joins
}

pub fn mark_live_replies(db: &Connection, rows: &mut [Value]) -> Result<()> {
    let mut segments = HashMap::new();
    for r in rows {
        if active(r) || !visible(r) || r["role"] != "assistant" {
            continue;
        }
        let Some(sid) = r["session_id"].as_str() else {
            continue;
        };
        if !segments.contains_key(sid) {
            let live: HashSet<_> = joined_replies(db, sid)?.into_values().flatten().collect();
            segments.insert(sid.to_owned(), live);
        }
        if id(r).is_some_and(|k| segments[sid].contains(&k)) {
            r["active"] = 1.into();
            r["compacted"] = 0.into();
        }
    }
    Ok(())
}

pub fn rewind_repaired_replies(tx: &Transaction<'_>, sid: &str, target: i64) -> Result<()> {
    for (join, parts) in joined_replies(tx, sid)? {
        if join >= target {
            for row in parts {
                tx.execute("UPDATE messages SET body=json_set(body,'$.compacted',0) WHERE session_id=? AND rowid=? AND json_extract(body,'$.active')=0",params![sid,row])?;
            }
        }
    }
    Ok(())
}

/// Keys are indices in the supplied message slice, independent of allocation addresses.
pub fn prepare_repaired_replies(
    db: &Connection,
    sid: &str,
    messages: &mut [Value],
    tail: usize,
    covered: &HashSet<i64>,
    rewind: &mut Vec<i64>,
) -> Result<HashMap<usize, Vec<i64>>> {
    let rows = stored_rows(db, sid)?;
    let mut out = HashMap::new();
    let start = messages.len().saturating_sub(tail);
    for (i, m) in messages.iter_mut().enumerate().skip(start) {
        if !plain(m) || uid(m).is_none() || absorbed(m).is_empty() {
            continue;
        }
        let wanted = reply_uids(m);
        let parts: Vec<_> = rows
            .iter()
            .filter(|r| {
                active(r) && plain(r) && uid(r).is_some_and(|u| wanted.iter().any(|k| k == u))
            })
            .collect();
        if parts.is_empty()
            || !parts
                .iter()
                .all(|r| id(r).is_some_and(|k| covered.contains(&k)))
        {
            continue;
        }
        let src = parts[0];
        if m["_row_id"].as_i64().is_some_and(|k| Some(k) != id(src)) {
            continue;
        }
        if parts.len() == 1 {
            if reply_uids(src) != wanted {
                continue;
            }
            let show = if model_join(src) {
                if src["content"] == m["content"] {
                    false
                } else {
                    let old = archived(src, &rows);
                    if !old.is_empty()
                        && id(src).is_some_and(|k| rewind.contains(&k))
                        && m["content"].as_str().is_some_and(|s| !s.trim().is_empty())
                    {
                        rewind.extend(old);
                        true
                    } else {
                        continue;
                    }
                }
            } else if src["display_kind"].is_null() && src["content"] == m["content"] {
                true
            } else {
                continue;
            };
            if show {
                if let Some(md) = m["display_metadata"].as_object_mut() {
                    md.remove("model_only");
                }
                continue;
            }
        } else {
            if !matches_repaired(m, &parts) {
                continue;
            }
            if let Some(ids) = m["_absorbed_row_ids"].as_array().filter(|a| !a.is_empty()) {
                let live: Vec<_> = ids
                    .iter()
                    .filter_map(Value::as_i64)
                    .filter(|k| rows.iter().any(|r| active(r) && id(r) == Some(*k)))
                    .collect();
                if live
                    != parts
                        .iter()
                        .skip(1)
                        .filter_map(|r| id(r))
                        .collect::<Vec<_>>()
                {
                    continue;
                }
            }
        }
        let originals: Vec<Vec<i64>> = parts
            .iter()
            .map(|r| {
                if model_join(r) {
                    archived(r, &rows)
                } else {
                    id(r).into_iter().collect()
                }
            })
            .collect();
        if originals.iter().any(Vec::is_empty)
            || !(m["display_metadata"].is_null() || m["display_metadata"].is_object())
        {
            continue;
        }
        let ids: Vec<_> = originals.into_iter().flatten().collect();
        rewind.extend(&ids);
        out.insert(i, ids);
        m["display_metadata"]["model_only"] = true.into();
    }
    Ok(out)
}

pub fn later_copy_ids(rows: &[Value], display: bool) -> HashSet<i64> {
    let mut tools = HashMap::new();
    let mut text: HashMap<(String, &str), &Value> = HashMap::new();
    let mut skip = HashSet::new();
    for r in rows.iter().filter(|r| {
        visible(r) && r["role"] == "tool" && !flag(&r["display_metadata"]["model_only"])
    }) {
        if let (Some(u), Some(slot)) = (uid(r), r["display_order"].as_i64()) {
            let first = tools
                .entry((u, r["timestamp"].to_string()))
                .or_insert((slot, r));
            if slot < first.0 {
                *first = (slot, r);
            }
        }
    }
    for r in rows.iter().filter(|r| visible(r)) {
        let (Some(u), Some(k)) = (uid(r), id(r)) else {
            continue;
        };
        if r["role"] == "tool" {
            if let Some((slot, old)) = tools.get(&(u, r["timestamp"].to_string())) {
                if r["display_order"].as_i64().is_some_and(|n| n > *slot)
                    && (!active(old) || old["content"] != r["content"])
                {
                    skip.insert(k);
                }
            }
        } else if display
            && matches!(r["role"].as_str(), Some("assistant" | "user"))
            && r["display_kind"] != "steer"
            && !flag(&r["_compressed_summary"])
            && r["tool_calls"].is_null()
        {
            let Some(s) = r["content"].as_str() else {
                continue;
            };
            let key = json!([u, r["role"], r["timestamp"], r["display_kind"]]).to_string();
            if let Some(&old) = text.get(&(key.clone(), s)) {
                if !active(old) || old["session_id"] != r["session_id"] {
                    skip.insert(k);
                }
            } else if s.trim() != s && !flag(&r["display_metadata"]["model_only"]) {
                text.entry((key, s.trim())).or_insert(r);
            }
        }
    }
    skip
}

crate::native::inputs::fields! {
    Msg {
        compressed_summary ["_compressed_summary"],
        content,
        display_kind,
        display_metadata || {},
        role,
        row_id ["_row_id"],
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        active,
        compacted,
        role,
    }
}

crate::native::inputs::required! {
    Join {
        content,
    }
    Msg {
        content,
        message_uid,
    }
    Original {
        active,
        content,
        display_kind,
        display_order,
        role,
        session_id,
        timestamp,
    }
    Row {
        absorbed_message_uids,
        active,
        compacted,
        content,
        display_kind,
        display_metadata,
        display_order,
        id,
        message_uid,
        role,
        session_id,
        timestamp,
        tool_calls,
    }
    Source {
        content,
        display_kind,
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Row {
        absorbed_message_uids ["absorbed_message_uids"],
    }
}

crate::native::inputs::assign! {
    Msg {
        set_display_metadata ["display_metadata"],
    }
}

crate::native::inputs::checks! {
    Msg {
        has_compressed_summary ["_compressed_summary"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        row_id_is_not_null ["_row_id"] ne => null,
    }
    Row {
        has_active ["active"] truthy,
        role_is_assistant ["role"] eq => "assistant",
    }
}
