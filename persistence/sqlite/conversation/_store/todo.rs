//! Read the most recent valid paired todo result from the compression lineage.
use super::{
    identity::uid_list,
    sql_common::{in_one_read, resume_lineage_ids},
};
use rusqlite::{params, Connection, Result};
use serde_json::{json, Value};
use std::collections::HashMap;

pub const MAX_TODO_RESULT_CHARS: usize = 512_000;

fn decoded(v: &Value) -> Value {
    if let Some(s) = v.as_str() {
        serde_json::from_str(s).unwrap_or_default()
    } else {
        v.clone()
    }
}
fn todo_name(name: &Value) -> bool {
    matches!(name.as_str(), Some("todo" | "todo_list"))
}
fn paired(calls: &Value, id: &str) -> bool {
    decoded(calls).as_array().is_some_and(|list| {
        list.iter().any(|call| {
            if crate::session_rules::turns::coalesce_tool_call_id(call) != id {
                return false;
            }
            let f = &call["function"];
            if todo_name(&f["name"]) {
                return true;
            }
            if f["name"] != "tool_call" {
                return false;
            }
            decoded(&f["arguments"])["calls"]
                .as_array()
                .is_some_and(|inner| inner.iter().any(|v| todo_name(&v["name"])))
        })
    })
}
fn copies(m: &Value) -> Vec<String> {
    let mut keys = vec![json!([
        m["role"],
        m["content"],
        m["timestamp"],
        m["tool_call_id"],
        m["tool_calls"],
        m["tool_name"]
    ])
    .to_string()];
    if let Some(id) = m["display_identity"].as_str() {
        keys.push(format!("hash:{id}"));
    }
    let mut uids = uid_list(
        m.get("_absorbed_message_uids")
            .unwrap_or(&m["absorbed_message_uids"]),
    );
    if let Some(uid) = m["message_uid"].as_str().filter(|s| !s.is_empty()) {
        uids.push(uid.to_owned());
    }
    keys.extend(uids.into_iter().map(|id| format!("uid:{id}")));
    keys
}
fn revision_valid(v: &Value) -> bool {
    v.is_null()
        || v.is_boolean()
        || v.is_number()
        || v.as_str()
            .is_some_and(|s| s.is_empty() || s.trim().parse::<i64>().is_ok())
}

pub fn get_latest_todo_result(
    db: &Connection,
    sid: &str,
    max_chars: Option<usize>,
) -> Result<Option<String>> {
    if sid.is_empty() {
        return Ok(None);
    }
    let limit = max_chars.unwrap_or(MAX_TODO_RESULT_CHARS);
    in_one_read(db, |conn| {
        let ids = resume_lineage_ids(conn, sid)?;
        let mut removed = HashMap::<String, i64>::new();
        let mut query=conn.prepare("SELECT rowid,body FROM messages WHERE session_id=?1
            AND json_extract(body,'$.role')='tool' AND coalesce(json_extract(body,'$.tool_name'),'todo_list') IN ('todo','todo_list')
            AND COALESCE(json_extract(body,'$.active'),1)=0 AND COALESCE(json_extract(body,'$.compacted'),0)=0")?;
        for id in &ids {
            let mut rows = query.query([id])?;
            while let Some(row) = rows.next()? {
                let rid: i64 = row.get(0)?;
                let Ok(m) = serde_json::from_str::<Value>(&row.get::<_, String>(1)?) else {
                    continue;
                };
                for key in copies(&m) {
                    removed
                        .entry(key)
                        .and_modify(|v| *v = (*v).max(rid))
                        .or_insert(rid);
                }
            }
        }
        let mut candidates=conn.prepare("SELECT rowid,seq,body FROM messages WHERE session_id=?1
            AND json_extract(body,'$.role')='tool' AND coalesce(json_extract(body,'$.tool_name'),'todo_list') IN ('todo','todo_list')
            AND (COALESCE(json_extract(body,'$.active'),1)=1 OR json_extract(body,'$.compacted')=1)
            AND length(json_extract(body,'$.content'))<=?2 ORDER BY seq DESC")?;
        let mut previous = conn.prepare(
            "SELECT body FROM messages WHERE session_id=?1 AND seq<?2
            AND json_extract(body,'$.role') IN ('assistant','user','system')
            AND (COALESCE(json_extract(body,'$.active'),1)=1 OR json_extract(body,'$.compacted')=1)
            ORDER BY seq DESC LIMIT 1",
        )?;
        for id in ids.iter().rev() {
            let mut rows = candidates.query(params![id, limit])?;
            while let Some(row) = rows.next()? {
                let rid: i64 = row.get(0)?;
                let seq: i64 = row.get(1)?;
                let Ok(m) = serde_json::from_str::<Value>(&row.get::<_, String>(2)?) else {
                    continue;
                };
                let Some(call_id) = m["tool_call_id"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if !removed.is_empty()
                    && copies(&m)
                        .iter()
                        .any(|k| removed.get(k).is_some_and(|&n| n > rid))
                {
                    continue;
                }
                let mut prior = previous.query(params![id, seq])?;
                let Some(p) = prior.next()? else {
                    continue;
                };
                let Ok(assistant) = serde_json::from_str::<Value>(&p.get::<_, String>(0)?) else {
                    continue;
                };
                if assistant["role"] != "assistant" || !paired(&assistant["tool_calls"], call_id) {
                    continue;
                }
                let Some(content) = m["content"].as_str() else {
                    continue;
                };
                let Ok(data) = serde_json::from_str::<Value>(content) else {
                    continue;
                };
                if data["todos"].is_array() && revision_valid(&data["revision"]) {
                    return Ok(Some(content.to_owned()));
                }
            }
        }
        Ok(None)
    })
}

crate::native::inputs::fields! {
    Arguments {
        calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        function,
        id,
    }
    Data {
        revision || 0,
        todos,
    }
    Function {
        arguments,
        name,
    }
}

crate::native::inputs::required! {
    Prior {
        role,
        tool_calls,
    }
    Row {
        absorbed_message_uids,
        content,
        display_identity,
        id,
        message_uid,
        tool_call_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Inner {
        name,
    }
}

crate::native::inputs::checks! {
    Function {
        name_is_not_tool_call ["name"] ne => "tool_call",
    }
}
