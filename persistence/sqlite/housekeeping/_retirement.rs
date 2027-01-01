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
pub fn prune_after_retry_horizon(tx: &Transaction<'_>) -> Result<()> {
    prune_retired_tombstones(
        tx,
        crate::persistence::authority::vocabulary::RETRY_HORIZON_S as f64,
    )
}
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

crate::native::inputs::required! {
    Row {
        admission_id,
        principal_id,
        request_id,
        target_session_id,
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn prune_preserves_permanent_fences_and_stamps_legacy_workers() -> Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch("CREATE TABLE state_meta(key PRIMARY KEY,value)")?;
        let put = |key: String, v: &str| {
            tx.execute("INSERT INTO state_meta VALUES(?,?)", params![key, v])
        };
        put(
            format!("{ADMISSION_PREFIX}id"),
            r#"{"admission_id":"id","principal_id":"p","target_session_id":"s","request_id":"r","retired_at":1}"#,
        )?;
        for key in [
            identity_key("p", "s", "r"),
            steer_evidence_key("id"),
            format!("{RESULT_PREFIX}id"),
            format!("{WORKER_PREFIX}legacy"),
        ] {
            put(key, "{}")?;
        }
        put(format!("{RETIRED_PREFIX}permanent"), r#"{"retired_at":1}"#)?;
        for prefix in [WORKER_PREFIX, RETIRED_PREFIX, ROUTE_FENCE_PREFIX] {
            put(format!("{prefix}old"), r#"{"expires":true,"retired_at":1}"#)?;
        }
        prune_after_retry_horizon(&tx)?;
        assert_eq!(
            tx.query_row("SELECT count(*) FROM state_meta", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
        for key in [
            format!("{RETIRED_PREFIX}permanent"),
            format!("{WORKER_PREFIX}legacy"),
        ] {
            assert!(tx.query_row(
                "SELECT json_extract(value,'$.retired_at')>0 FROM state_meta WHERE key=?",
                [key],
                |r| r.get::<_, bool>(0)
            )?);
        }
        Ok(())
    }
}
