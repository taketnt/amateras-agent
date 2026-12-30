use crate::persistence::sqlite::workers::{
    _receipt::WorkerResult, _runtime_workers::worker_states,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::BTreeSet;
pub const QUEUE_HOLD_PREFIX: &str = "gateway.queue_hold.v1.";

pub fn held_requests(db: &Connection, sid: &str) -> rusqlite::Result<BTreeSet<String>> {
    let raw = db
        .query_row(
            "SELECT value FROM state_meta WHERE key=?1",
            [format!("{QUEUE_HOLD_PREFIX}{sid}")],
            |r| {
                let bytes = match r.get_ref(0)? {
                    rusqlite::types::ValueRef::Text(bytes)
                    | rusqlite::types::ValueRef::Blob(bytes) => bytes,
                    _ => return Ok(None),
                };
                Ok(serde_json::from_slice::<BTreeSet<String>>(bytes).ok())
            },
        )
        .optional()?;
    match raw {
        Some(None) => {
            eprintln!("Unreadable queue hold. Stop the session again to hold it.");
            Ok(BTreeSet::new())
        }
        other => Ok(other.flatten().unwrap_or_default()),
    }
}
pub fn add_held(
    tx: &Transaction<'_>,
    sid: &str,
    ids: impl IntoIterator<Item = String>,
) -> WorkerResult<BTreeSet<String>> {
    let mut set = held_requests(tx, sid)?;
    let previous = set.len();
    set.extend(ids);
    if set.len() != previous {
        tx.execute("INSERT INTO state_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![format!("{QUEUE_HOLD_PREFIX}{sid}"),serde_json::to_string(&set)?])?;
    }
    Ok(set)
}
pub fn release_hold(tx: &Transaction<'_>, sid: &str) -> rusqlite::Result<bool> {
    Ok(tx.execute(
        "DELETE FROM state_meta WHERE key=?1",
        [format!("{QUEUE_HOLD_PREFIX}{sid}")],
    )? != 0)
}
pub fn inherit_hold(
    tx: &Transaction<'_>,
    sid: &str,
    replaced: &str,
    request_id: &str,
) -> WorkerResult<()> {
    let old: Option<String> = tx
        .query_row(
            "SELECT request_id FROM session_admissions WHERE admission_id=?1",
            [replaced],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(old) = old {
        if held_requests(tx, sid)?.contains(&old) {
            add_held(tx, sid, [request_id.to_owned()])?;
        }
    }
    Ok(())
}
pub fn resume_hold(tx: &Transaction<'_>, sid: &str) -> WorkerResult<bool> {
    let unknown:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM session_admissions WHERE target_session_id=?1 AND status='unknown')",[sid],|r|r.get(0))?;
    if unknown || worker_states(tx, sid)?.contains("unknown") {
        return Ok(true);
    }
    release_hold(tx, sid)?;
    Ok(false)
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn invalid_storage_holds_nothing_and_unknown_work_keeps_stop() -> WorkerResult<()> {
        let mut db = Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE state_meta(key PRIMARY KEY,value);
CREATE TABLE sessions(id,parent_session_id,end_reason,source,model_config);
CREATE TABLE worker_executions(session_id,status);
CREATE TABLE session_admissions(admission_id,request_id,target_session_id,status);
INSERT INTO session_admissions VALUES('old','a','s','unknown');
INSERT INTO state_meta VALUES('gateway.queue_hold.v1.s',NULL);",
        )?;
        assert!(held_requests(&tx, "s")?.is_empty());
        add_held(&tx, "s", ["a".into(), "a".into()])?;
        inherit_hold(&tx, "s", "old", "b")?;
        assert!(resume_hold(&tx, "s")?);
        tx.execute("DELETE FROM session_admissions", [])?;
        tx.execute("INSERT INTO worker_executions VALUES('s','unknown')", [])?;
        assert!(resume_hold(&tx, "s")?);
        assert_eq!(
            held_requests(&tx, "s")?,
            BTreeSet::from(["a".into(), "b".into()])
        );
        tx.execute("DELETE FROM worker_executions", [])?;
        assert!(!resume_hold(&tx, "s")?);
        assert!(!release_hold(&tx, "s")?);
        Ok(())
    }
}
