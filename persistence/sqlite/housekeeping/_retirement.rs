use super::super::{
    conversation::_store::{
        retirement::RETIRED_PREFIX,
        terminal::{
            identity_key, steer_evidence_key, ADMISSION_PREFIX, RESULT_PREFIX, WORKER_PREFIX,
        },
    },
    gateway::_routes::ROUTE_FENCE_PREFIX,
};
use rusqlite::{params, Error, Result, Transaction};
pub fn prune_retired_tombstones(tx: &Transaction<'_>, older_than: f64) -> Result<()> {
    if !older_than.is_finite() || older_than < 0.0 {
        return Err(Error::InvalidQuery);
    }
    let now = crate::cron::jobs_time::now_epoch();
    let cutoff = now - older_than;
    for prefix in [ADMISSION_PREFIX, WORKER_PREFIX] {
        tx.execute("UPDATE state_meta SET value=json_set(value,'$.retired_at',?) WHERE key GLOB ? AND CASE WHEN json_valid(value) THEN json_extract(value,'$.retired_at') IS NULL ELSE 0 END",params![now,format!("{prefix}*")])?;
    }
    let mut stmt=tx.prepare("SELECT key,json_extract(value,'$.admission_id'),json_extract(value,'$.principal_id'),json_extract(value,'$.target_session_id'),json_extract(value,'$.request_id') FROM state_meta WHERE key GLOB ? AND CASE WHEN json_valid(value) THEN json_extract(value,'$.retired_at')<? ELSE 0 END")?;
    let records = stmt
        .query_map(params![format!("{ADMISSION_PREFIX}*"), cutoff], |r| {
            Ok([
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ])
        })?
        .collect::<Result<Vec<_>>>()?;
    for [key, id, principal, sid, request] in records {
        if key != format!("{ADMISSION_PREFIX}{id}") {
            return Err(Error::InvalidQuery);
        }
        tx.execute(
            "DELETE FROM state_meta WHERE key IN (?,?,?,?)",
            params![
                key,
                format!("{RESULT_PREFIX}{id}"),
                identity_key(&principal, &sid, &request),
                steer_evidence_key(&id)
            ],
        )?;
    }
    for prefix in [WORKER_PREFIX, RETIRED_PREFIX, ROUTE_FENCE_PREFIX] {
        tx.execute("DELETE FROM state_meta WHERE key GLOB ? AND CASE WHEN json_valid(value) THEN json_extract(value,'$.retired_at')<? AND (? OR json_extract(value,'$.expires')) ELSE 0 END",params![format!("{prefix}*"),cutoff,prefix==WORKER_PREFIX])?;
    }
    Ok(())
}
