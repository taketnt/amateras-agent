//! Check both the admission ledger and worker ledger in the caller's snapshot.
use super::_runtime::{decode, meta, refuse, sql_error, text, RuntimeResult};
use crate::persistence::{
    authority::runtime::DeleteFootprint,
    core::identity::SessionId,
    sqlite::conversation::_store::{
        local::{local_lineage_owner, POLICY_PREFIX},
        local_lineage::validate_local_lineage,
        sql_common::{resume_lineage_ids, CONTINUATION_EDGE},
    },
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    time::{SystemTime, UNIX_EPOCH},
};

fn clock() -> RuntimeResult<f64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| refuse("storage_unavailable"))?
        .as_secs_f64())
}

fn check_ledger(
    db: &Connection,
    ids: &[String],
    queue: bool,
    allow_running: bool,
) -> RuntimeResult<bool> {
    let mut running = false;
    let mut q=db.prepare("SELECT status FROM session_admissions WHERE target_session_id=?1 AND
        (status IN ('started','unknown') OR (?2 AND status='queued'))
        UNION ALL SELECT status FROM worker_executions WHERE session_id=?1 AND status IN ('registered','running','unknown')").map_err(sql_error)?;
    for sid in ids {
        let mut rows = q.query(params![text(sid)?, queue]).map_err(sql_error)?;
        while let Some(r) = rows.next().map_err(sql_error)? {
            let state: String = r.get(0).map_err(sql_error)?;
            if state == "unknown" {
                return Err(refuse("unknown_execution"));
            }
            running = true;
        }
    }
    if running && !allow_running {
        return Err(refuse("session_busy"));
    }
    Ok(running)
}

fn leases(db: &Connection, sid: &str, now: f64) -> RuntimeResult<(bool, bool)> {
    if db.query_row("SELECT ended_at IS NOT NULL AND coalesce(end_reason,'')='compression' FROM sessions WHERE id=?1",[sid],|r|r.get::<_,bool>(0))
        .optional().map_err(sql_error)?.unwrap_or(false){return Ok((false,false));}
    let chain = resume_lineage_ids(db, sid).map_err(sql_error)?;
    if chain.len() >= 100 {
        return Err(refuse("session_busy"));
    }
    let root = chain.first().ok_or_else(|| refuse("not_found"))?;
    let owner = local_lineage_owner(db, sid).map_err(sql_error)?;
    db.query_row("SELECT EXISTS(SELECT 1 FROM compression_locks WHERE session_id=?1 AND expires_at>?2),
        EXISTS(SELECT 1 FROM session_turn_leases WHERE conversation_id IN (?1,?3,?4) AND expires_at>?2)",
        params![sid,now,root,owner],|r|Ok((r.get(0)?,r.get(1)?))).map_err(sql_error)
}

fn check(db: &Connection, ids: &[String], queue: bool, branch: bool) -> RuntimeResult<()> {
    check_ledger(db, ids, queue, branch)?;
    let now = clock()?;
    for sid in ids {
        let (compression, turn) = leases(db, sid, now)?;
        if compression || (turn && !branch) {
            return Err(refuse("session_busy"));
        }
    }
    Ok(())
}
pub fn require_not_executing(db: &Connection, ids: &[String]) -> RuntimeResult<()> {
    check_ledger(db, ids, false, false).map(|_| ())
}
pub fn require_idle(db: &Connection, ids: &[String]) -> RuntimeResult<()> {
    check(db, ids, true, false)
}
pub fn require_target_advanceable(db: &Connection, ids: &[String]) -> RuntimeResult<()> {
    check(db, ids, false, false)
}
pub fn require_branchable(db: &Connection, ids: &[String]) -> RuntimeResult<()> {
    check(db, ids, false, true)
}

pub fn has_active_branch_turn(db: &Connection, ids: &[String]) -> RuntimeResult<bool> {
    if check_ledger(db, ids, false, true)? {
        return Ok(true);
    }
    let now = clock()?;
    for sid in ids {
        if leases(db, sid, now)?.1 {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn active_turn_transcript_mark(db: &Connection, ids: &[String]) -> RuntimeResult<Option<i64>> {
    db.query_row(
        "SELECT min(transcript_mark) FROM session_admissions WHERE target_session_id IN
        (SELECT value FROM json_each(?1)) AND status='started'",
        [serde_json::json!(ids).to_string()],
        |r| r.get(0),
    )
    .map_err(sql_error)
}

/// The host must establish history ownership for every cross-session edge.
pub fn delete_targets(
    db: &Connection,
    sid: &str,
    same_owner: &dyn Fn(&str, &str) -> bool,
) -> RuntimeResult<Vec<String>> {
    text(sid)?;
    let owner = local_lineage_owner(db, sid).map_err(sql_error)?;
    let mut targets = BTreeSet::from([sid.to_owned(), owner.clone()]);
    if let Some(raw) = meta(db, &format!("{POLICY_PREFIX}{owner}"))? {
        let receipt = decode(&raw)?;
        validate_local_lineage(db, &receipt).map_err(refuse)?;
        for key in receipt["lineage"].as_array().into_iter().flatten() {
            targets
                .insert(text(key.as_str().ok_or_else(|| refuse("storage_unavailable"))?)?.into());
        }
    }
    let mut queue: VecDeque<_> = targets
        .iter()
        .cloned()
        .map(|s| (s, sid.to_owned()))
        .collect();
    // Source labels alone do not prove delegation. Index explicit markers
    // once, including delegates whose physical parent has since moved.
    let mut delegates: HashMap<String, Vec<String>> = HashMap::new();
    let mut marked=db.prepare("SELECT id,parent_session_id,json_extract(model_config,'$._delegate_from') FROM sessions
        WHERE CASE WHEN json_valid(model_config) THEN json_type(model_config,'$._delegate_from')='text' END").map_err(sql_error)?;
    let mut rows = marked.query([]).map_err(sql_error)?;
    while let Some(row) = rows.next().map_err(sql_error)? {
        let child: String = row.get(0).map_err(sql_error)?;
        let parent: Option<String> = row.get(1).map_err(sql_error)?;
        let marker: String = row.get(2).map_err(sql_error)?;
        if let Some(parent) = parent.filter(|id| id != &marker) {
            delegates.entry(parent).or_default().push(child.clone())
        }
        delegates.entry(marker).or_default().push(child);
    }
    let mut q=db.prepare(&format!("SELECT c.id FROM sessions p JOIN sessions c ON c.parent_session_id=p.id WHERE p.id=?1 AND {CONTINUATION_EDGE}
        UNION SELECT p.id FROM sessions c JOIN sessions p ON c.parent_session_id=p.id WHERE c.id=?1 AND {CONTINUATION_EDGE}")).map_err(sql_error)?;
    while let Some((node, anchor)) = queue.pop_front() {
        let rows = q
            .query_map([&node], |r| Ok((r.get::<_, String>(0)?, false)))
            .map_err(sql_error)?;
        let children = delegates
            .remove(&node)
            .into_iter()
            .flatten()
            .map(|id| Ok((id, true)));
        for row in rows.chain(children) {
            let (next, delegate) = row.map_err(sql_error)?;
            if targets.contains(&next) || (!delegate && !same_owner(&anchor, &next)) {
                continue;
            }
            if targets.len() >= 10000 {
                return Err(refuse("storage_unavailable"));
            }
            targets.insert(next.clone());
            queue.push_back((next.clone(), if delegate { next } else { anchor.clone() }));
        }
    }
    targets.remove(sid);
    Ok(std::iter::once(sid.to_string()).chain(targets).collect())
}

pub fn delete_footprint(
    db: &Connection,
    sid: &str,
    same_owner: &dyn Fn(&str, &str) -> bool,
) -> RuntimeResult<DeleteFootprint> {
    let targets = delete_targets(db, sid, same_owner)?;
    let mut q=db.prepare("SELECT id FROM sessions WHERE parent_session_id IN (SELECT value FROM json_each(?1)) ORDER BY id").map_err(sql_error)?;
    let children = q
        .query_map([serde_json::json!(targets).to_string()], |r| {
            Ok(SessionId(r.get(0)?))
        })
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    Ok(DeleteFootprint {
        targets: targets.into_iter().map(SessionId).collect(),
        children,
    })
}
