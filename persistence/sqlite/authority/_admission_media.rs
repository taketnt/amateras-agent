//! Resolve durable references inside SQLite. No file is removed by this layer.
use crate::{
    persistence::sqlite::{
        _state::keys::prefix_range,
        conversation::_store::{
            media::{retire_media, PREFIX, SPILLOVER_PREFIX},
            sql_common::in_one_read,
        },
    },
    session_rules::media::{admission_media_references, hosted_document_references},
};
use rusqlite::{params, Connection, Error::InvalidQuery, Result, Transaction};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

fn parse(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|_| InvalidQuery)
}
fn path(item: &Value) -> Result<&str> {
    item["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(InvalidQuery)
}

fn held_media_paths(db: &Connection, root: &Path) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let mut q=db.prepare("SELECT status,request_id,json_extract(payload_json,'$.attachments_v1.media','$.native_text_v1.media','$.api_turn_v1.media'),
            CASE WHEN status!='terminal' AND request_id LIKE 'hosted:%' THEN json_extract(payload_json,'$.text') END
            FROM session_admissions WHERE status!='terminal' OR json_type(payload_json,'$.api_turn_v1.media') IS NOT NULL")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let status: String = row.get(0)?;
        let request: String = row.get(1)?;
        let sets = parse(&row.get::<_, String>(2)?)?;
        for i in if status == "terminal" { 2..3 } else { 0..3 } {
            if sets[i].is_null() {
                continue;
            }
            for item in sets[i].as_array().ok_or(InvalidQuery)? {
                found.insert(path(item)?.to_owned());
            }
        }
        if let Some(text) = row.get::<_, Option<String>>(3)? {
            for item in hosted_document_references(&request, &json!({"text":text}), root) {
                found.insert(path(&item)?.to_owned());
            }
        }
    }
    Ok(found)
}

fn mentions(db: &Connection, refs: &[Value], after: i64) -> Result<BTreeSet<String>> {
    let mut needles = Vec::new();
    let mut found = BTreeSet::new();
    for item in refs {
        let raw = path(item)?;
        let name = raw
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .ok_or(InvalidQuery)?;
        let digest = item["sha256"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(InvalidQuery)?;
        for sep in ["/", "\\"] {
            let tail = format!("{digest}{sep}{name}");
            let quoted = json!(tail).to_string();
            needles.push((tail, quoted[1..quoted.len() - 1].to_owned(), raw));
        }
    }
    if needles.is_empty() {
        return Ok(found);
    }
    let mut q = db.prepare("SELECT json_extract(body,'$.content') FROM messages WHERE rowid>?1")?;
    let mut rows = q.query([after])?;
    while let Some(row) = rows.next()? {
        let Some(text) = row.get::<_, Option<String>>(0)? else {
            continue;
        };
        for (needle, escaped, raw) in &needles {
            if text.contains(needle) || text.contains(escaped) {
                found.insert((*raw).to_owned());
            }
        }
    }
    Ok(found)
}

pub fn history_mentions(db: &Connection, refs: &[Value]) -> Result<(i64, BTreeSet<String>)> {
    in_one_read(db, |db| {
        let last = db.query_row("SELECT coalesce(max(rowid),0) FROM messages", [], |r| {
            r.get(0)
        })?;
        Ok((last, mentions(db, refs, 0)?))
    })
}

pub fn unheld_media(
    tx: &Transaction<'_>,
    refs: &[Value],
    after: i64,
    retain_history: bool,
    root: &Path,
) -> Result<(Vec<Value>, BTreeSet<String>)> {
    let mut held = held_media_paths(tx, root)?;
    if retain_history {
        held.extend(mentions(tx, refs, after)?);
    }
    let mut candidates = Vec::new();
    for item in refs {
        if !held.contains(path(item)?) {
            candidates.push(item.clone());
        }
    }
    Ok((candidates, held))
}

pub fn settled_media(db: &Connection) -> Result<Vec<Vec<Value>>> {
    let mut q=db.prepare("SELECT payload_json FROM session_admissions WHERE status='terminal' AND (json_type(payload_json,'$.attachments_v1.media') IS NOT NULL OR json_type(payload_json,'$.native_text_v1.media') IS NOT NULL)")?;
    let rows = q.query_map([], |r| {
        Ok(admission_media_references(&parse(&r.get::<_, String>(0)?)?))
    })?;
    rows.collect()
}
pub fn record_retired_media(tx: &Transaction<'_>, refs: &[Value]) -> Result<usize> {
    retire_media(tx, &json!({"attachments_v1":{"media":refs}}), "", None)
}
pub fn retired_candidates(db: &Connection, media: bool) -> Result<Vec<(String, Value)>> {
    let (start, end) =
        prefix_range(if media { PREFIX } else { SPILLOVER_PREFIX }).ok_or(InvalidQuery)?;
    let mut q =
        db.prepare("SELECT key,value FROM state_meta WHERE key>=?1 AND key<?2 ORDER BY key")?;
    let rows = q.query_map(params![start, end], |r| {
        Ok((r.get(0)?, parse(&r.get::<_, String>(1)?)?))
    })?;
    rows.collect()
}
pub fn drop_retired_candidates(tx: &Transaction<'_>, keys: &[String]) -> Result<usize> {
    if keys
        .iter()
        .any(|s| !s.starts_with(PREFIX) && !s.starts_with(SPILLOVER_PREFIX))
    {
        return Err(InvalidQuery);
    }
    let mut delete = tx.prepare("DELETE FROM state_meta WHERE key=?")?;
    keys.iter().try_fold(0, |n, k| Ok(n + delete.execute([k])?))
}
