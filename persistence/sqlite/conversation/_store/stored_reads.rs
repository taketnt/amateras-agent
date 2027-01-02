//! Transcript cursor, handoff and session picker reads against the JSON store.
use super::{
    lineage_tail::lineage_rows,
    sql_common::{in_one_read, resume_lineage_ids, CONTINUATION_EDGE},
    timeline::{flatten, preview},
    uid_projection::{flag, id, stored_rows, uid},
};
use rusqlite::{params, Connection, OptionalExtension, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub fn display_generations(db: &Connection, segments: &[String]) -> Result<Vec<(Value, i64)>> {
    in_one_read(db, |db| {
        let set = lineage_rows(db, segments, true)?;
        Ok(set
            .rows
            .into_iter()
            .filter_map(|r| {
                let k = id(&r)?;
                Some((r, set.first_ids.get(&k).copied().unwrap_or(k)))
            })
            .collect())
    })
}

pub fn transcript_lineage_ids(db: &Connection, sid: &str) -> Result<Vec<String>> {
    let delegated=db.query_row("SELECT CASE WHEN json_valid(model_config) THEN coalesce(json_extract(model_config,'$._delegate_from'),'')!='' ELSE 0 END FROM sessions WHERE id=?1",
        [sid],|r|r.get::<_,bool>(0)).optional()?.unwrap_or(false);
    if delegated {
        resume_lineage_ids(db, sid)
    } else {
        Ok(vec![sid.to_owned()])
    }
}

pub fn transcript_cursor_state(
    db: &Connection,
    sid: &str,
    through: i64,
    lineage: &[String],
) -> Result<(i64, i64, i64)> {
    let ids = if lineage.is_empty() {
        json!([sid])
    } else {
        json!(lineage)
    };
    db.query_row("WITH ids AS (SELECT value FROM json_each(?1))
        SELECT count(*) FILTER (WHERE coalesce(json_extract(body,'$.active'),1)=1 AND (session_id<>?2 OR rowid<=?3)),
        count(*) FILTER (WHERE json_extract(body,'$.active')=0),
        (SELECT coalesce(sum(revision),0) FROM sessions WHERE id IN ids)
        FROM messages WHERE session_id IN ids",params![ids.to_string(),sid,through],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
}

pub fn transcript_display_index_complete(db: &Connection, sid: &str) -> Result<bool> {
    db.query_row("SELECT NOT EXISTS(SELECT 1 FROM messages WHERE session_id=? AND
        (coalesce(json_extract(body,'$.active'),1)=1 OR json_extract(body,'$.compacted')=1)
        AND (json_extract(body,'$.display_order') IS NULL OR json_extract(body,'$.display_identity') IS NULL))",[sid],|r|r.get(0))
}

fn handoff(r: &Value) -> bool {
    matches!(r["role"].as_str(), Some("user" | "assistant"))
        && !flag(&r["display_metadata"]["model_only"])
        && r["display_kind"] != "hidden"
        && (flag(&r["_compressed_summary"])
            || r["content"].as_str().is_some_and(|s| {
                s.contains("[CONTEXT COMPACTION") || s.contains("[CONTEXT SUMMARY]")
            }))
}

pub fn transcript_handoff_rows(
    db: &Connection,
    shown: &[i64],
    segments: &[String],
) -> Result<HashMap<i64, Vec<Value>>> {
    in_one_read(db, |db| {
        let mut rows = Vec::new();
        for sid in segments {
            rows.extend(stored_rows(db, sid)?);
        }
        rows.sort_by_key(id);
        // Walk the store once. A handoff belongs to the first displayed
        // occurrence of its UID at or after that handoff, never a prior copy.
        let wanted: HashSet<_> = shown.iter().copied().collect();
        let mut pending: HashMap<String, Vec<Value>> = HashMap::new();
        let mut found = HashMap::new();
        for row in rows {
            let Some(k) = id(&row) else { continue };
            let key = uid(&row).map(str::to_owned);
            if wanted.contains(&k) {
                let mut matches = key
                    .as_ref()
                    .and_then(|u| pending.remove(u))
                    .unwrap_or_default();
                if handoff(&row) {
                    matches.push(row);
                }
                if !matches.is_empty() {
                    found.insert(k, matches);
                }
            } else if let Some(u) = key {
                if handoff(&row) {
                    pending.entry(u).or_default().push(row);
                }
            }
        }
        Ok(found)
    })
}

pub fn transcript_handoffs_shown_before(
    db: &Connection,
    sid: &str,
    before: i64,
    handoffs: &[(Option<String>, Value)],
) -> Result<Vec<Value>> {
    let shown = display_generations(db, &[sid.to_owned()])?;
    Ok(shown
        .into_iter()
        .filter_map(|(r, pos)| {
            (pos < before
                && handoff(&r)
                && handoffs.iter().any(|(u, c)| match uid(&r) {
                    Some(k) => u.as_deref() == Some(k),
                    None => u.is_none() && &r["content"] == c,
                }))
            .then_some(r)
        })
        .collect())
}

pub struct SegmentPage {
    pub rows: Vec<(Value, (i64, i64))>,
    pub before: Option<Value>,
    pub full: bool,
    pub edge: Option<(i64, i64)>,
    pub start: Option<i64>,
}

pub fn transcript_segment_page(
    db: &Connection,
    sid: &str,
    latest: bool,
    after: Option<(i64, i64)>,
    count: usize,
    inclusive: bool,
) -> Result<SegmentPage> {
    let shown = display_generations(db, &[sid.to_owned()])?;
    let at = after.map(|(pos, k)| {
        shown
            .iter()
            .find(|(r, first)| id(r) == Some(k) || *first == k)
            .map_or(pos, |(_, slot)| *slot)
    });
    let eligible = |p: i64| {
        at.is_none_or(|bound| {
            (p == bound && inclusive) || (if latest { p < bound } else { p > bound })
        })
    };
    let mut selected: Vec<_> = shown.iter().filter(|(_, pos)| eligible(*pos)).collect();
    if latest {
        selected = selected.split_off(selected.len().saturating_sub(count));
    } else {
        selected.truncate(count);
    }
    let start = selected.first().map(|(_, slot)| *slot);
    let before = start.and_then(|s| {
        shown
            .iter()
            .rev()
            .find(|(_, pos)| *pos < s)
            .map(|(r, _)| r.clone())
    });
    let rows: Vec<_> = selected
        .into_iter()
        .map(|(r, slot)| (r.clone(), (*slot, *slot)))
        .collect();
    let edge = (if latest { rows.first() } else { rows.last() }).map(|(_, e)| *e);
    Ok(SegmentPage {
        full: rows.len() == count,
        rows,
        before,
        edge,
        start,
    })
}

pub use self::transcript_segment_page as segment_page_messages;

pub fn transcript_tool_calls_before(
    db: &Connection,
    segments: &[String],
    before: i64,
    limit: usize,
) -> Result<Vec<(Value, Value)>> {
    let mut q=db.prepare("SELECT body FROM messages WHERE session_id IN (SELECT value FROM json_each(?1))
        AND rowid<?2 AND json_extract(body,'$.role')='assistant' AND json_extract(body,'$.tool_calls') IS NOT NULL ORDER BY rowid DESC LIMIT ?3")?;
    let rows = q.query_map(params![json!(segments).to_string(), before, limit], |r| {
        let v: Value = serde_json::from_str(&r.get::<_, String>(0)?)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        Ok((
            v["tool_calls"].clone(),
            v.get("_tool_call_uids")
                .unwrap_or(&v["tool_call_uids"])
                .clone(),
        ))
    })?;
    rows.collect()
}

pub fn sessions_in_workspace(
    db: &Connection,
    ids: &[String],
    workspace: &str,
) -> Result<HashSet<String>> {
    let trimmed = workspace.trim_end_matches(['/', '\\']);
    let key = if trimmed.is_empty() {
        workspace
    } else {
        trimmed
    };
    if key.is_empty() {
        return Ok(HashSet::new());
    }
    let mut q=db.prepare("SELECT id,coalesce(git_repo_root,''),coalesce(cwd,'') FROM sessions WHERE id IN (SELECT value FROM json_each(?1))")?;
    let mut rows = q.query([json!(ids).to_string()])?;
    let mut out = HashSet::new();
    while let Some(r) = rows.next()? {
        let git: String = r.get(1)?;
        let cwd: String = r.get(2)?;
        if git == key
            || (git.is_empty()
                && cwd.strip_prefix(key).is_some_and(|rest| {
                    rest.is_empty() || trimmed.is_empty() || rest.starts_with(['/', '\\'])
                }))
        {
            out.insert(r.get(0)?);
        }
    }
    Ok(out)
}

pub fn picker_session_facts(
    db: &Connection,
    roots: &[String],
    unlisted: &[String],
    segments: &[String],
) -> Result<Value> {
    in_one_read(db, |db| {
        let mut out = json!({"roots":{},"unlisted":{},"replies":{}});
        let mut q = db.prepare(&format!(
            "SELECT id,cwd,git_repo_root,pinned,{} FROM sessions s WHERE id=?1",
            super::sql_common::sql_session_last_active("s")
        ))?;
        for sid in roots.iter().chain(unlisted) {
            if let Some(row)=q.query_row([sid],|r|Ok(json!({"id":r.get::<_,String>(0)?,"cwd":r.get::<_,Option<String>>(1)?,
                "git_repo_root":r.get::<_,Option<String>>(2)?,"pinned":r.get::<_,bool>(3)?,"last_active":r.get::<_,Option<f64>>(4)?}))).optional()? {
                if roots.contains(sid){out["roots"][sid.as_str()]=row.clone();}
                if unlisted.contains(sid){out["unlisted"][sid.as_str()]=row;}
            }
        }
        for sid in segments {
            let set = lineage_rows(db, std::slice::from_ref(sid), true)?;
            let last = set
                .rows
                .iter()
                .rev()
                .filter(|r| r["role"] == "assistant" && !flag(&r["_compressed_summary"]))
                .map(|r| preview(&flatten(&r["content"])))
                .find(|s| !s.is_empty());
            out["replies"][sid.as_str()] = json!(last);
        }
        Ok(out)
    })
}

pub fn current_segments_on(db: &Connection, ids: &[String]) -> Result<HashMap<String, String>> {
    let mut result = HashMap::new();
    let mut q=db.prepare(&format!("SELECT c.id FROM sessions c JOIN sessions p ON p.id=c.parent_session_id WHERE p.id=?1 AND {CONTINUATION_EDGE} ORDER BY c.started_at DESC,c.id DESC LIMIT 1"))?;
    for sid in ids {
        let Some(entry)=db.query_row("SELECT (SELECT CASE WHEN json_valid(value) THEN json_extract(value,'$.entry.session_id') END FROM state_meta WHERE key='gateway.local_policy.v1:'||s.id)
            FROM sessions s WHERE s.id=?1",[sid],|r|r.get::<_,Option<String>>(0)).optional()? else {continue;};
        let mut target = sid.clone();
        if let Some(entry) = entry.filter(|s| !s.is_empty()) {
            target = entry;
        } else {
            let mut seen = HashSet::new();
            while seen.insert(target.clone()) {
                let Some(child) = q
                    .query_row([&target], |r| r.get::<_, String>(0))
                    .optional()?
                else {
                    break;
                };
                target = child;
            }
        }
        result.insert(sid.clone(), target);
    }
    Ok(result)
}

pub fn session_current_segments(
    db: &Connection,
    ids: &[String],
) -> Result<HashMap<String, String>> {
    in_one_read(db, |db| current_segments_on(db, ids))
}

pub fn subagent_session_ids(db: &Connection, subagent: &str, marker: &str) -> Result<Vec<String>> {
    if marker.is_empty()
        || !marker
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut q=db.prepare("SELECT id FROM sessions WHERE source='subagent' AND CASE WHEN json_valid(model_config) THEN json_extract(model_config,?1)=?2 ELSE 0 END ORDER BY started_at DESC,id DESC")?;
    let rows = q.query_map(params![format!("$.{marker}"), subagent], |r| r.get(0))?;
    rows.collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        model_config,
    }
}

crate::native::inputs::required! {
    Copy {
        id,
    }
    Row {
        active,
        compacted,
        display_order,
        end_reason,
        entry,
        id,
        message_uid,
        timestamp,
    }
    Shown {
        content,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        delegate_from ["_delegate_from"],
    }
}
