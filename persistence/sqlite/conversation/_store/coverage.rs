//! Non-destructive coverage checks over original SQLite rowids.
//! Call with the same transaction that will commit the compaction.
//! Ambiguous evidence returns None or a conflict, never permission to discard a row.
use super::{messages_sql::parse_tool_calls, rules::is_image_part};
use rusqlite::{params, Connection, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

type Row = (i64, Value);
pub type Carried = (HashMap<i64, usize>, HashSet<i64>);
pub type Coverage = (Vec<i64>, HashSet<i64>);

fn active_rows(db: &Connection, sid: &str, watermark: Option<i64>) -> Result<Vec<Row>> {
    let mut q = db.prepare(
        "SELECT rowid,body FROM messages WHERE session_id=?1 AND (?2 IS NULL OR rowid<=?2)
        AND COALESCE(json_extract(body,'$.active'),1)=1 ORDER BY seq",
    )?;
    let rows = q.query_map(params![sid, watermark], |r| {
        let s: String = r.get(1)?;
        let v: Value = serde_json::from_str(&s).map_err(|_| rusqlite::Error::InvalidQuery)?;
        if !v.is_object() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok((r.get(0)?, v))
    })?;
    rows.collect()
}
fn uid(m: &Value) -> Option<&str> {
    m["message_uid"].as_str().filter(|s| !s.is_empty())
}
fn rid(m: &Value) -> Option<i64> {
    m["_row_id"].as_i64().filter(|n| *n > 0)
}
fn text_of(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|p| {
            matches!(
                p["type"].as_str(),
                Some("text" | "input_text" | "output_text")
            )
        })
        .map(|p| p["text"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn holds_as_block(inner: &str, outer: &str) -> bool {
    !inner.trim().is_empty()
        && outer.match_indices(inner).any(|(i, _)| {
            outer[..i]
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .trim()
                .is_empty()
                && outer[i + inner.len()..]
                    .split('\n')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .is_empty()
        })
}
pub fn images_replaced(stored: &Value, held: &Value) -> bool {
    let (Some(a), Some(b)) = (stored.as_array(), held.as_array()) else {
        return false;
    };
    a.len() == b.len()
        && a != b
        && a.iter()
            .zip(b)
            .all(|(old, new)| old == new || (is_image_part(old) && new["type"] == "text"))
}
fn same_calls(a: &Value, b: &Value) -> bool {
    a["role"] == b["role"]
        && a["tool_call_id"] == b["tool_call_id"]
        && parse_tool_calls(&a["tool_calls"]) == parse_tool_calls(&b["tool_calls"])
}
fn same_version(a: &Value, b: &Value) -> bool {
    uid(a) == uid(b)
        && [
            "tool_name",
            "display_kind",
            "display_metadata",
            "api_content",
            "reasoning",
            "reasoning_content",
            "reasoning_details",
            "codex_reasoning_items",
            "codex_message_items",
            "_tool_call_uid",
            "_tool_call_uids",
        ]
        .iter()
        .all(|k| a[*k] == b[*k])
}
fn same_payload(a: &Value, b: &Value) -> bool {
    same_calls(a, b) && a["content"] == b["content"]
}

pub fn refuse_stale_replacements(
    db: &Connection,
    sid: &str,
    held: &[Value],
) -> Result<HashMap<i64, i64>> {
    let rows = active_rows(db, sid, None)?;
    let named: HashSet<_> = held.iter().filter_map(rid).collect();
    let live: HashSet<_> = rows.iter().map(|r| r.0).collect();
    let mut replacements = HashMap::new();
    let mut claimed = HashSet::new();
    for m in held {
        let Some(old) = rid(m) else {
            continue;
        };
        if live.contains(&old) || replacements.contains_key(&old) || uid(m).is_none() {
            continue;
        }
        let mut candidates = rows
            .iter()
            .filter(|(id, v)| !named.contains(id) && !claimed.contains(id) && uid(v) == uid(m));
        let Some((id, v)) = candidates.next() else {
            continue;
        };
        if !same_payload(v, m) || !same_version(v, m) || candidates.next().is_some() {
            return Err(rusqlite::Error::InvalidParameterName(
                "held row was rewritten or is ambiguous".into(),
            ));
        }
        replacements.insert(old, *id);
        claimed.insert(*id);
    }
    Ok(replacements)
}

pub fn carried_tail_ids(
    db: &Connection,
    sid: &str,
    tail_ids: &[i64],
    held: &[Value],
) -> Result<Carried> {
    let rows = active_rows(db, sid, None)?;
    let mut counts = HashMap::new();
    for (_, row) in &rows {
        if let Some(id) = uid(row) {
            *counts.entry(id).or_insert(0usize) += 1;
        }
    }
    let mut carried = HashMap::new();
    let mut weak = HashSet::new();
    let mut used = HashSet::new();
    for (id, row) in &rows {
        if !tail_ids.contains(id) {
            continue;
        }
        let unique = uid(row).is_some_and(|s| counts.get(s) == Some(&1));
        let mut choices = held.iter().enumerate().filter(|(i, m)| {
            !used.contains(i)
                && same_calls(row, m)
                && same_version(row, m)
                && (rid(m) == Some(*id) || (unique && rid(m).is_none()))
        });
        let Some((i, m)) = choices.next() else {
            continue;
        };
        if choices.next().is_some() {
            continue;
        }
        if !same_payload(row, m) {
            if !unique
                || !(images_replaced(&row["content"], &m["content"])
                    || (m["_db_row_snapshot"] == *row
                        && holds_as_block(&text_of(&row["content"]), &text_of(&m["content"]))))
            {
                continue;
            }
            weak.insert(*id);
        }
        used.insert(i);
        carried.insert(*id, i);
    }
    Ok((carried, weak))
}
pub fn carried_tail_slots(carried: &HashMap<i64, usize>, count: usize, tail: usize) -> usize {
    carried
        .values()
        .filter(|&&i| i >= count.saturating_sub(tail) && i < count)
        .count()
}
fn merged_run(rows: &[Row], msg: &Value, width: usize) -> Option<Vec<i64>> {
    if width < 2 || width > rows.len() || msg["role"] != "user" {
        return None;
    }
    let expected = msg["content"].as_str()?;
    let mut found = None;
    for window in rows.windows(width) {
        if !window
            .iter()
            .all(|(_, m)| m["role"] == "user" && m["content"].is_string())
        {
            continue;
        }
        let combined = window
            .iter()
            .filter_map(|(_, m)| m["content"].as_str())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if combined == expected {
            if found.is_some() {
                return None;
            }
            found = Some(window.iter().map(|r| r.0).collect());
        }
    }
    found
}
pub fn proved_coverage(
    db: &Connection,
    sid: &str,
    covered: Option<&[i64]>,
    unresolved: &[Value],
    watermark: Option<i64>,
) -> Result<Option<Coverage>> {
    let Some(ids) = covered else {
        return Ok(None);
    };
    let rows = active_rows(db, sid, watermark)?;
    let active: HashSet<_> = rows.iter().map(|r| r.0).collect();
    let mut proved = Vec::new();
    let mut merged = HashSet::new();
    for &id in ids {
        if !active.contains(&id) {
            return Ok(None);
        }
        if !proved.contains(&id) {
            proved.push(id);
        }
    }
    for msg in unresolved {
        if !msg.is_object() {
            continue;
        }
        if msg["_retired_durable_rows"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        {
            return Ok(None);
        }
        if let Some(width) = msg["_merged_durable_rows"].as_u64().filter(|n| *n > 1) {
            let Some(run) = merged_run(&rows, msg, width as usize) else {
                return Ok(None);
            };
            for (i, id) in run.into_iter().enumerate() {
                if i > 0
                    && !msg["_absorbed_row_ids"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| v.as_i64() == Some(id)))
                {
                    merged.insert(id);
                }
                proved.push(id);
            }
            continue;
        }
        let mut matches = rows.iter().filter(|(id, v)| {
            rid(msg).is_none_or(|r| r == *id)
                && same_payload(v, msg)
                && (uid(msg).is_none() || uid(v) == uid(msg))
                && (uid(msg).is_none() || same_version(v, msg))
        });
        if let Some((id, _)) = matches.next() {
            if matches.next().is_some() {
                return Ok(None);
            }
            proved.push(*id);
            if msg["_retired_row"] == true && msg["_own_row"] != true {
                merged.insert(*id);
            }
        } else if msg["_db_persisted"] == true || msg["_retired_row"] == true || rid(msg).is_some()
        {
            return Ok(None);
        }
    }
    let mut seen = HashSet::new();
    proved.retain(|id| seen.insert(*id));
    Ok(Some((proved, merged)))
}
pub fn uncounted_merged_rows(tail: &[Value]) -> usize {
    tail.iter()
        .filter(|m| m.is_object() && rid(m).is_none())
        .map(|m| {
            let merged = m["_merged_durable_rows"].as_u64().unwrap_or(0) as usize;
            let absorbed = m["_absorbed_row_ids"].as_array().map_or(0, Vec::len);
            merged
                .saturating_sub(1)
                .saturating_sub(absorbed)
                .saturating_add(m["_unnamed_durable_rows"].as_u64().unwrap_or(0) as usize)
        })
        .fold(0usize, usize::saturating_add)
}
pub fn tail_originals<'a>(active: &'a [i64], tail: usize, merged: &HashSet<i64>) -> &'a [i64] {
    let mut width = tail;
    loop {
        let window = &active[active.len().saturating_sub(width)..];
        let need = tail.saturating_add(window.iter().filter(|id| merged.contains(*id)).count());
        if need <= width || width >= active.len() {
            return window;
        }
        width = need;
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        row_id ["_row_id"],
        tool_call_id,
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        id,
    }
    Part {
        text || "",
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Found {
        id,
    }
    Row {
        content,
        display_kind,
        display_metadata,
        id,
        role,
        session_id,
        timestamp,
        tool_call_id,
        tool_calls,
        tool_name,
    }
    Serialized {
        display_metadata,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Held {
        content,
        display_kind || null,
        role,
        row_id ["_row_id"],
        timestamp,
        tool_call_id || null,
        tool_calls,
        tool_name || null,
    }
    Now {
        type_field ["type"],
    }
    Retired {
        content || null,
        role || "",
        tool_call_id || null,
        tool_call_ids,
    }
}

crate::native::inputs::checks! {
    Message {
        role_is_not_user ["role"] ne => "user",
    }
    Now {
        type_is_text ["type"] eq => "text",
    }
}
