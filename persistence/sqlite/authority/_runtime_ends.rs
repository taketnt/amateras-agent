//! Epoch changes and session end operations. Host ownership must be held through commit.
use super::_runtime::{epoch, meta, put, refuse, sql_error, text, write, RuntimeResult};
use crate::persistence::sqlite::conversation::_store::{
    local::{local_lineage_owner, POLICY_PREFIX},
    retirement::VIEWER_CLOSE_PREFIX,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

pub fn current_epoch(db: &Connection) -> RuntimeResult<Option<i64>> {
    db.query_row(
        "SELECT epoch FROM runtime_epoch WHERE singleton=1",
        [],
        |r| r.get(0),
    )
    .optional()
    .map_err(sql_error)
}

pub fn begin_runtime_epoch(
    db: &mut Connection,
    instance: &str,
    assert_profile_owner: impl FnOnce() -> RuntimeResult<()>,
) -> RuntimeResult<i64> {
    text(instance)?;
    write(db, |tx| {
        assert_profile_owner()?;
        let n=tx.execute("INSERT INTO runtime_epoch(singleton,epoch,instance_id) VALUES(1,1,?1)
            ON CONFLICT(singleton) DO UPDATE SET epoch=runtime_epoch.epoch+1,instance_id=excluded.instance_id
            WHERE runtime_epoch.epoch BETWEEN 1 AND 9223372036854775806",[instance]).map_err(sql_error)?;
        if n != 1 {
            return Err(refuse("stale_epoch"));
        }
        current_epoch(tx)?.ok_or_else(|| refuse("stale_epoch"))
    })
}

pub fn persist_close(
    tx: &Transaction<'_>,
    owner: i64,
    sid: &str,
    record: &str,
) -> RuntimeResult<()> {
    epoch(tx, owner)?;
    put(tx, &format!("{VIEWER_CLOSE_PREFIX}{}", text(sid)?), record)
}

pub fn forget_persisted_close(
    tx: &Transaction<'_>,
    owner: i64,
    sid: &str,
    record: &str,
) -> RuntimeResult<bool> {
    epoch(tx, owner)?;
    Ok(tx
        .execute(
            "DELETE FROM state_meta WHERE key=? AND value=?",
            params![format!("{VIEWER_CLOSE_PREFIX}{sid}"), record],
        )
        .map_err(sql_error)?
        == 1)
}

pub fn stored_close(db: &Connection, sid: &str) -> RuntimeResult<Option<String>> {
    meta(db, &format!("{VIEWER_CLOSE_PREFIX}{sid}"))
}
pub fn stored_closes(db: &Connection) -> RuntimeResult<Vec<(String, String)>> {
    let mut q = db
        .prepare("SELECT substr(key,?1),value FROM state_meta WHERE key GLOB ?2 ORDER BY key")
        .map_err(sql_error)?;
    let rows = q
        .query_map(
            params![
                VIEWER_CLOSE_PREFIX.len() + 1,
                format!("{VIEWER_CLOSE_PREFIX}*")
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(sql_error)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)
}

pub fn forget_finished_closes(tx: &Transaction<'_>, owner: i64) -> RuntimeResult<usize> {
    epoch(tx, owner)?;
    tx.execute("DELETE FROM state_meta WHERE key IN (SELECT c.key FROM state_meta c
        JOIN state_meta r ON r.key=?1||substr(c.key,?2)
        JOIN sessions s ON s.id=CASE WHEN json_valid(r.value) THEN json_extract(r.value,'$.entry.session_id') END
        WHERE c.key GLOB ?3 AND s.ended_at IS NOT NULL AND coalesce(s.end_reason,'')<>'compression'
        AND NOT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id IN (substr(c.key,?2),s.id) AND status!='terminal')
        AND NOT EXISTS(SELECT 1 FROM worker_executions WHERE session_id IN (substr(c.key,?2),s.id) AND status!='terminal'))",
        params![POLICY_PREFIX,VIEWER_CLOSE_PREFIX.len()+1,format!("{VIEWER_CLOSE_PREFIX}*")]).map_err(sql_error)
}

pub fn pending_ledger_status(db: &Connection, key: &str) -> RuntimeResult<Option<String>> {
    db.query_row("SELECT status FROM session_admissions WHERE target_session_id=?1 AND status!='terminal'
        UNION ALL SELECT status FROM worker_executions WHERE session_id=?1 AND status!='terminal' LIMIT 1",
        [key],|r|r.get(0)).optional().map_err(sql_error)
}

pub fn end_unless_ledger_busy(
    tx: &Transaction<'_>,
    sid: &str,
    key: Option<&str>,
    reason: &str,
    now: f64,
) -> RuntimeResult<bool> {
    if !now.is_finite() {
        return Err(refuse("invalid_params"));
    }
    let chat = tx
        .query_row("SELECT chat_id FROM sessions WHERE id=?1", [sid], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()
        .map_err(sql_error)?
        .flatten();
    let local = local_lineage_owner(tx, sid).map_err(sql_error)?;
    for id in [
        Some(sid),
        key,
        chat.as_deref().filter(|s| s.starts_with("local-")),
        Some(&local),
    ]
    .into_iter()
    .flatten()
    {
        if !id.is_empty() && pending_ledger_status(tx, id)?.is_some() {
            return Ok(false);
        }
    }
    tx.execute("UPDATE sessions SET ended_at=?1,end_reason=?2,runtime_revision=runtime_revision+1 WHERE id=?3 AND ended_at IS NULL",
        params![now,text(reason)?,sid]).map_err(sql_error)?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
pub fn finalize_webhook(
    tx: &Transaction<'_>,
    owner: i64,
    sid: &str,
    admission: &str,
    generation: i64,
    admission_epoch: i64,
    reason: &str,
    now: f64,
) -> RuntimeResult<bool> {
    if !now.is_finite() || generation < 0 {
        return Err(refuse("invalid_params"));
    }
    Ok(tx.execute("UPDATE sessions SET ended_at=?1,end_reason=?2,runtime_revision=runtime_revision+1
        WHERE id=?3 AND ended_at IS NULL AND runtime_generation=?4
        AND EXISTS(SELECT 1 FROM runtime_epoch WHERE singleton=1 AND epoch=?5)
        AND EXISTS(SELECT 1 FROM session_admissions WHERE admission_id=?6 AND target_session_id=?3
            AND status='terminal' AND generation=?4 AND owner_epoch=?7)
        AND NOT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=?3 AND status!='terminal')
        AND NOT EXISTS(SELECT 1 FROM worker_executions WHERE session_id=?3 AND status!='terminal')",
        params![now,text(reason)?,sid,generation,owner,admission,admission_epoch]).map_err(sql_error)?==1)
}
