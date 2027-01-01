//! Session tombstone checks and compact terminal receipts.
use super::terminal::{encode_result, load_result, RESULT_PREFIX};
use super::{media, terminal};
use crate::persistence::{
    authority::vocabulary::admission_fingerprint,
    sqlite::{
        authority::_queue_hold::QUEUE_HOLD_PREFIX,
        workers::{_receipt::drop_annotation_pages, _runtime_workers::clear_detached_reservation},
    },
};
use crate::persistence::{core::canonical::canonical_dumps, sqlite::housekeeping::state_meta::get};
use rusqlite::{params, Connection, Error::InvalidQuery, Result, Transaction};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

pub const RETIRED_PREFIX: &str = "gateway.retired_session.v1.";
pub const VIEWER_CLOSE_PREFIX: &str = "gateway.viewer_close.v1:";
pub fn retired_in(db: &Connection, session: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM state_meta WHERE key=?)",
        [format!("{RETIRED_PREFIX}{session}")],
        |r| r.get(0),
    )
}
pub fn create_conflict(
    db: &Connection,
    session: &str,
) -> rusqlite::Result<Option<(&'static str, &'static str)>> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
        [session],
        |r| r.get(0),
    )?;
    Ok(if exists {
        Some(("session_exists", "Session already exists"))
    } else if retired_in(db, session)? {
        Some((
            "session_deleted",
            "Session was deleted; its id cannot be reused",
        ))
    } else {
        None
    })
}
pub(crate) fn compact_result(db: &Connection, id: &str) -> rusqlite::Result<usize> {
    compact_saved_result(db, id, false)
}

fn compact_saved_result(db: &Connection, id: &str, strict: bool) -> Result<usize> {
    let key = format!("{RESULT_PREFIX}{id}");
    let Some(raw) = get(db, &key)? else {
        return Ok(0);
    };
    let mut doc = match load_result(&raw) {
        Ok(doc) if doc.is_object() => doc,
        _ if !strict => return Ok(0),
        _ => return Err(InvalidQuery),
    };
    if let Some(result) = doc["result"].as_object_mut() {
        for field in ["last_reasoning", "tools", "_turn_user_row"] {
            result.remove(field);
        }
        result.insert("messages".into(), json!([]));
    }
    let updated = canonical_dumps(&encode_result(doc));
    checked(db.execute("UPDATE state_meta SET value=? WHERE key=?", [updated, key])?)?;
    Ok(raw.chars().count())
}

pub const ORDERED_MUTATION_TRANSCRIPT_FIELDS: &[&str] = &["target_message", "summary", "title"];

pub fn prefix_derived_local_prefixes(value: &str) -> bool {
    ["bot-chat:", "a2a:"]
        .iter()
        .any(|part| value.starts_with(part))
}

pub const ORDERED_RECEIPT_SESSION_PATHS: &[&str] = &[
    "$.result.session_id",
    "$.result.target_message.session_id",
    "$.result.target_session_id",
    "$.result.previous_target_session_id",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        session_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        entry,
        lineage,
        request_id || "",
        result,
    }
    Value {
        result,
    }
}

crate::native::inputs::required! {
    Receipt {
        payload_digest,
    }
    Row {
        admission_id,
        execution_id,
        payload_json,
        principal_id,
        request_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    States {
        unknown ["unknown"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Receipt {
        session_id,
    }
    Value {
        session_id,
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_result ["result"],
        set_result_json ["result_json"] => null,
    }
    Row {
        set_lineage_json ["lineage_json"],
        set_payload_json ["payload_json"],
        set_receipts ["receipts"],
        set_retired_at ["retired_at"],
    }
    Value {
        set_result ["result"],
    }
}

fn checked(n: usize) -> Result<()> {
    if n == 1 {
        Ok(())
    } else {
        Err(InvalidQuery)
    }
}

fn save(tx: &Transaction<'_>, key: &str, value: &Value) -> Result<()> {
    checked(tx.execute(
        "INSERT INTO state_meta(key,value) VALUES(?,?)",
        params![key, canonical_dumps(value)],
    )?)
}

// Keep storage column names, nullability and integer counters intact. A
// terminal record is consumed by the same decoder as a live ledger row.
fn records(db: &Connection, sql: &str, key: &str) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(sql)?;
    let rows = stmt.query_map([key], |row| {
        let mut record = json!({});
        for (i, name) in row.as_ref().column_names().into_iter().enumerate() {
            use rusqlite::types::ValueRef;
            record[name] = match row.get_ref(i)? {
                ValueRef::Integer(n) => n.into(),
                ValueRef::Real(n) => n.into(),
                ValueRef::Null => Value::Null,
                ValueRef::Text(s) => std::str::from_utf8(s).map_err(|_| InvalidQuery)?.into(),
                ValueRef::Blob(_) => return Err(InvalidQuery),
            };
        }
        Ok(record)
    })?;
    rows.collect()
}

fn terminal_admissions(
    tx: &Transaction<'_>,
    sid: &str,
    root: Option<&Path>,
    now: f64,
) -> Result<()> {
    let admissions = records(
        tx,
        "SELECT * FROM session_admissions WHERE target_session_id=?",
        sid,
    )?;
    let n = admissions.len();
    for mut row in admissions {
        if row["status"] != "terminal" {
            return Err(InvalidQuery);
        }
        let field = |k: &str| row[k].as_str().ok_or(InvalidQuery);
        let id = field("admission_id")?.to_owned();
        let request = field("request_id")?;
        let identity = terminal::identity_key(field("principal_id")?, sid, request);
        let payload = serde_json::from_str(field("payload_json")?).map_err(|_| InvalidQuery)?;
        media::retire_media(tx, &payload, request, root)?;
        row["payload_json"] = json!("{}");
        row["lineage_json"] = json!("[]");
        row["retired_at"] = json!(now);
        compact_saved_result(tx, &id, true)?;
        save(tx, &format!("{}{id}", terminal::ADMISSION_PREFIX), &row)?;
        save(tx, &identity, &json!(id))?;
    }
    if tx.execute(
        "DELETE FROM session_admissions WHERE target_session_id=?",
        [sid],
    )? != n
    {
        return Err(InvalidQuery);
    }
    Ok(())
}

fn terminal_workers(tx: &Transaction<'_>, sid: &str, now: f64) -> Result<()> {
    let workers = records(
        tx,
        "SELECT * FROM worker_executions WHERE session_id=?",
        sid,
    )?;
    let n = workers.len();
    let closing = admission_fingerprint(sid, &json!({"operation":"execution.finish","payload":{}}));
    for mut row in workers {
        if row["status"] != "terminal" {
            return Err(InvalidQuery);
        }
        let id = row["execution_id"].as_str().ok_or(InvalidQuery)?.to_owned();
        let mut receipts=records(tx,"SELECT sequence,payload_digest,result_json FROM worker_receipts WHERE execution_id=? ORDER BY sequence",&id)?;
        for receipt in &mut receipts {
            if receipt["payload_digest"] != closing {
                receipt["result_json"] = Value::Null
            }
        }
        if tx.execute("DELETE FROM worker_receipts WHERE execution_id=?", [&id])? != receipts.len()
        {
            return Err(InvalidQuery);
        }
        row["receipts"] = Value::Array(receipts);
        row["retired_at"] = json!(now);
        save(tx, &format!("{}{id}", terminal::WORKER_PREFIX), &row)?;
        drop_annotation_pages(tx, &id).map_err(|_| InvalidQuery)?;
        clear_detached_reservation(tx, &id).map_err(|_| InvalidQuery)?;
    }
    if tx.execute("DELETE FROM worker_executions WHERE session_id=?", [sid])? != n {
        return Err(InvalidQuery);
    }
    Ok(())
}

/// Preserve request identity and outcome, never an embedded transcript.
pub fn retire_mutation_receipts(tx: &Transaction<'_>, ids: &[String]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let named = ORDERED_RECEIPT_SESSION_PATHS
        .iter()
        .map(|path| format!("json_extract(value,'{path}') IN (SELECT value FROM json_each(?1))"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut stmt=tx.prepare(&format!("SELECT key,value FROM state_meta WHERE key GLOB 'gateway.mutation.v1.*' AND CASE WHEN json_valid(value) THEN ({named}) END"))?;
    let rows = stmt
        .query_map([json!(ids).to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>>>()?;
    for (key, raw) in rows {
        let mut receipt: Value = serde_json::from_str(&raw).map_err(|_| InvalidQuery)?;
        let mut changed = false;
        for field in ORDERED_MUTATION_TRANSCRIPT_FIELDS {
            if let Some(value) = receipt["result"].get_mut(*field) {
                *value = Value::Null;
                changed = true
            }
        }
        if changed {
            checked(tx.execute(
                "UPDATE state_meta SET value=? WHERE key=?",
                params![canonical_dumps(&receipt), key],
            )?)?
        }
    }
    Ok(())
}

pub fn retire_routes(
    tx: &Transaction<'_>,
    ids: &[String],
    expiring: &HashSet<String>,
    now: f64,
) -> Result<()> {
    for sid in ids {
        let key = format!("{RETIRED_PREFIX}{sid}");
        let mut marker = json!({"retired_at":now,"own":true});
        if expiring.contains(sid) {
            marker["expires"] = json!(true);
            tx.execute("INSERT INTO state_meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value
                WHERE CASE WHEN json_valid(state_meta.value) THEN json_extract(state_meta.value,'$.expires') END",params![key,marker.to_string()])?;
        } else {
            // Never narrow an older unscoped fence to this profile.
            checked(tx.execute("INSERT INTO state_meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=CASE
                WHEN NOT json_valid(state_meta.value) THEN json_remove(excluded.value,'$.own')
                WHEN json_extract(state_meta.value,'$.own') IS NOT NULL OR json_extract(state_meta.value,'$.expires') THEN excluded.value
                ELSE json_remove(excluded.value,'$.own') END",params![key,marker.to_string()])?)?;
        }
        if !retired_in(tx, sid)? {
            return Err(InvalidQuery);
        }
        for prefix in [
            "gateway.api.settings.v1.",
            QUEUE_HOLD_PREFIX,
            "codex.persistent_turn.v1.",
            VIEWER_CLOSE_PREFIX,
            "gateway.prompts.v1.",
        ] {
            tx.execute(
                "DELETE FROM state_meta WHERE key=?",
                [format!("{prefix}{sid}")],
            )?;
        }
        let prefix = format!("provider_outage:{sid}:");
        tx.execute("DELETE FROM state_meta WHERE key>=?1 AND key<?2 AND instr(substr(key,length(?1)+1),':')=0",params![prefix,format!("provider_outage:{sid};")])?;
    }
    tx.execute("DELETE FROM gateway_routing WHERE CASE WHEN json_valid(entry_json) THEN json_extract(entry_json,'$.session_id') IN (SELECT value FROM json_each(?)) END",[json!(ids).to_string()])?;
    Ok(())
}

pub(crate) fn retire_sessions(
    tx: &Transaction<'_>,
    ids: &[String],
    root: Option<&Path>,
) -> Result<()> {
    let now = crate::cron::jobs_time::now_epoch();
    media::retire_spillover(tx, ids)?;
    for sid in ids {
        terminal_admissions(tx, sid, root, now)?;
        terminal_workers(tx, sid, now)?;
    }
    retire_mutation_receipts(tx, ids)?;
    retire_routes(tx, ids, &HashSet::new(), now)
}
