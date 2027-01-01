//! Settle only assistant replies still owned by the specified session and turn.
use super::reply_hold_rows::held_row_parts;
use rusqlite::{params, OptionalExtension, Result, Transaction};
use serde_json::Value;
use std::collections::HashSet;

const REPAIRED_HOLDS_KEY: &str = "reply_holds_added_by_repair";

fn body(raw: &str) -> Result<Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .filter(Value::is_object)
        .ok_or(rusqlite::Error::InvalidQuery)
}

fn eligible(v: &Value) -> bool {
    v["role"] == "assistant"
        && ((v["active"] != 0 && v["active"] != false)
            || v["compacted"] == 1
            || v["compacted"] == true)
}

fn save(tx: &Transaction<'_>, sid: &str, id: i64, v: &Value) -> Result<()> {
    if tx.execute(
        "UPDATE messages SET body=?3 WHERE session_id=?1 AND rowid=?2",
        params![sid, id, v.to_string()],
    )? != 1
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

pub fn settle_reply_visibility(
    tx: &Transaction<'_>,
    sid: &str,
    id: Option<i64>,
    turn: &str,
    hidden: bool,
) -> Result<bool> {
    if turn.is_empty() || sid.is_empty() {
        return Ok(false);
    }
    let mut q = tx.prepare(
        "SELECT rowid,body FROM messages WHERE session_id=?1 AND (?2 IS NULL OR rowid=?2)
        AND (instr(body,'pending_silence_turn')>0 OR instr(body,'settled_silence_turn')>0)",
    )?;
    let mut pending = Vec::new();
    let mut settled = false;
    let mut rows = q.query(params![sid, id])?;
    let kind = if hidden {
        Value::from("hidden")
    } else {
        Value::Null
    };
    while let Some(row) = rows.next()? {
        let mut v = body(&row.get::<_, String>(1)?)?;
        if !eligible(&v) {
            continue;
        }
        let md = &v["display_metadata"];
        if md["pending_silence_turn"] == turn {
            if v["display_kind"] != "hidden" {
                return Ok(false);
            }
        } else if md["settled_silence_turn"] == turn {
            if v["display_kind"] != kind || !md["pending_silence_turn"].is_null() {
                return Ok(false);
            }
            settled = true;
            continue;
        } else {
            continue;
        }
        v["display_kind"] = kind.clone();
        let m = v["display_metadata"]
            .as_object_mut()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        m.remove("pending_silence_turn");
        m.insert("settled_silence_turn".into(), Value::from(turn));
        pending.push((row.get::<_, i64>(0)?, v));
    }
    drop(rows);
    if pending.is_empty() {
        return Ok(settled);
    }
    for (row, v) in pending {
        save(tx, sid, row, &v)?;
    }
    Ok(true)
}

pub fn pending_reply_holds(tx: &Transaction<'_>, sid: &str) -> Result<Vec<(String, String)>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut q = tx.prepare("SELECT body FROM messages WHERE session_id=?1 AND rowid=?2")?;
    for id in held_row_parts(tx, sid)? {
        let Some(raw) = q
            .query_row(params![sid, id], |r| r.get::<_, String>(0))
            .optional()?
        else {
            continue;
        };
        let v = body(&raw)?;
        if !eligible(&v) || v["display_kind"] != "hidden" {
            continue;
        }
        let md = &v["display_metadata"];
        if let (Some(t), Some(a)) = (
            md["pending_silence_turn"].as_str(),
            md["silence_admission_id"].as_str(),
        ) {
            let pair = (t.to_owned(), a.to_owned());
            if seen.insert(pair.clone()) {
                out.push(pair);
            }
        }
    }
    Ok(out)
}

pub fn repair_reply_hold(
    tx: &Transaction<'_>,
    sid: &str,
    id: i64,
    serialized: &Value,
) -> Result<()> {
    let raw: String = tx.query_row(
        "SELECT body FROM messages WHERE session_id=?1 AND rowid=?2",
        params![sid, id],
        |r| r.get(0),
    )?;
    let mut v = body(&raw)?;
    if v["role"] != "assistant" {
        return Ok(());
    }
    let incoming = &serialized["display_metadata"];
    let mut md = v["display_metadata"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(turn) = incoming["pending_silence_turn"]
        .as_str()
        .filter(|s| !s.is_empty())
    {
        if !v["display_kind"].is_null() || v["display_metadata"]["settled_silence_turn"] == turn {
            return Ok(());
        }
        tx.execute("INSERT INTO state_meta(key,value) VALUES(?1,'1') ON CONFLICT(key) DO UPDATE SET value=CAST(value AS INTEGER)+1",[REPAIRED_HOLDS_KEY])?;
        for key in ["pending_silence_turn", "silence_admission_id"] {
            if let Some(value) = incoming.get(key) {
                md.insert(key.into(), value.clone());
            }
        }
    } else if md.contains_key("pending_silence_turn") && serialized["display_kind"] == "hidden" {
        md.remove("pending_silence_turn");
        md.remove("silence_admission_id");
    } else {
        return Ok(());
    }
    v["display_kind"] = Value::from("hidden");
    v["display_metadata"] = Value::Object(md);
    save(tx, sid, id, &v)
}

crate::native::inputs::fields! {
    Metadata {
        pending_silence_turn,
        settled_silence_turn,
    }
}

pub const MAX_CHECKED: usize = 10_000;

crate::native::inputs::required! {
    Incoming {
        pending_silence_turn,
    }
    Serialized {
        display_kind,
        display_metadata,
    }
    TargetRow {
        display_metadata,
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Incoming {
        pending_silence_turn,
    }
    Original {
        pending_silence_turn,
    }
}

crate::native::inputs::edits! {
    Metadata {
        pop_pending_silence_turn remove ["pending_silence_turn"] => null,
        pop_silence_admission_id remove ["silence_admission_id"] => null,
    }
}

crate::native::inputs::assign! {
    Metadata {
        set_settled_silence_turn ["settled_silence_turn"],
    }
}

crate::native::inputs::checks! {
    Incoming {
        has_pending_silence_turn ["pending_silence_turn"] truthy,
    }
}
