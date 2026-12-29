//! Admission time takes precedence over in-process heartbeats.
use crate::session_rules::activity::{bound_activity_description, normalize_activity_provenance};
use rusqlite::{params, Connection, Result, Transaction};
use std::collections::BTreeSet;

pub fn ensure_turn_clock_schema(db: &Connection) -> Result<()> {
    super::sql_common::ensure_store_schema(db)?;
    crate::persistence::sqlite::workers::executions::ensure_worker_schema(db)?;
    db.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS sessions_turn_clock_end AFTER UPDATE OF ended_at ON sessions
      WHEN new.ended_at IS NOT NULL AND new.turn_started_at IS NOT NULL
      BEGIN UPDATE sessions SET turn_started_at=NULL WHERE id=new.id; END;",
    )
}

pub(crate) fn conversation(
    db: &Connection,
    sid: &str,
    ancestors: bool,
) -> Result<BTreeSet<String>> {
    let edge = if ancestors {
        "SELECT p.id FROM segment JOIN sessions c ON c.id=segment.id JOIN sessions p ON p.id=c.parent_session_id"
    } else {
        "SELECT c.id FROM segment JOIN sessions p ON p.id=segment.id JOIN sessions c ON c.parent_session_id=p.id"
    };
    let sql=format!("WITH RECURSIVE segment(id) AS (SELECT ?1 UNION {edge}
        WHERE p.end_reason='compression' AND coalesce(c.source,'')<>'tool'
        AND coalesce(json_extract(c.model_config,'$._branched_from'),'')<>p.id
        AND coalesce(json_extract(c.model_config,'$._delegate_from'),'')<>p.id
        AND coalesce(json_extract(c.model_config,'$._reset_from'),'')<>p.id) SELECT id FROM segment");
    let mut q = db.prepare(&sql)?;
    let mut ids = q
        .query_map([sid], |r| r.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>>>()?;
    let mut policies =
        db.prepare("SELECT key,value FROM state_meta WHERE key GLOB 'gateway.local_policy.v1:*'")?;
    let mut rows = policies.query([])?;
    while let Some(r) = rows.next()? {
        let key: String = r.get(0)?;
        let Some(owner) = key.strip_prefix("gateway.local_policy.v1:") else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&r.get::<_, String>(1)?) else {
            continue;
        };
        let Some(lineage) = v["lineage"].as_array() else {
            continue;
        };
        if owner == sid || lineage.iter().any(|s| s == sid) {
            ids.insert(owner.into());
            ids.extend(lineage.iter().filter_map(|s| s.as_str().map(str::to_owned)));
            break;
        }
    }
    Ok(ids)
}

pub fn running_claim_started_at(db: &Connection, sid: &str) -> Result<Option<f64>> {
    let mut earliest: Option<f64> = None;
    let mut q=db.prepare("SELECT min(started_at) FROM session_admissions WHERE status='started' AND target_session_id=?1")?;
    for id in conversation(db, sid, true)? {
        if let Some(start) = q.query_row([id], |r| r.get::<_, Option<f64>>(0))? {
            earliest = Some(earliest.map_or(start, |t| t.min(start)));
        }
    }
    Ok(earliest)
}

pub fn sync_turn_clock(tx: &Transaction<'_>, sid: &str) -> Result<()> {
    let started = running_claim_started_at(tx, sid)?;
    for id in conversation(tx, sid, false)? {
        tx.execute(
            "UPDATE sessions SET turn_started_at=?1 WHERE id=?2 AND ended_at IS NULL",
            params![started, id],
        )?;
    }
    Ok(())
}

pub fn restore_turn_clock(tx: &Transaction<'_>, sid: &str) -> Result<()> {
    tx.execute("UPDATE sessions SET turn_started_at=coalesce(?1,turn_started_at) WHERE id=?2 AND ended_at IS NULL",
        params![running_claim_started_at(tx,sid)?,sid])?;
    Ok(())
}

pub fn stamp_activity(
    tx: &Transaction<'_>,
    sid: &str,
    when: f64,
    description: Option<&str>,
    provenance: Option<&str>,
    start: Option<f64>,
) -> Result<()> {
    if !when.is_finite() || start.is_some_and(|t| !t.is_finite()) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let clock = if start.is_some() {
        running_claim_started_at(tx, sid)?.or(start)
    } else {
        None
    };
    tx.execute("UPDATE sessions SET last_activity_at=?1,last_activity_description=?2,last_activity_provenance=?3,
        turn_started_at=CASE WHEN ended_at IS NULL THEN coalesce(?4,turn_started_at) END WHERE id=?5
        AND (last_activity_at IS NULL OR last_activity_at<?1)",
        params![when,bound_activity_description(description),normalize_activity_provenance(provenance).as_str(),clock,sid])?;
    Ok(())
}

pub fn clear_activity(tx: &Transaction<'_>, sid: &str) -> Result<()> {
    tx.execute(
        "UPDATE sessions SET last_activity_description='',last_activity_provenance='unknown',
        turn_started_at=CASE WHEN ended_at IS NULL THEN ?1 END WHERE id=?2",
        params![running_claim_started_at(tx, sid)?, sid],
    )?;
    Ok(())
}
