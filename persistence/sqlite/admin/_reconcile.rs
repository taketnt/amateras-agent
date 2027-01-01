//! Additive-only reconciliation. Never synthesize a missing history table.
use super::_base::{facts, fail, sql, validate, AdminFile};
use crate::persistence::{
    core::{
        admin::{AdminResult, Facts, BROWSE_RECONCILE_BUDGET_S},
        errors::PersistenceError,
    },
    sqlite::conversation::_store::{
        search::ensure_search_schema, turn_clock::ensure_turn_clock_schema,
    },
};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::json;
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn require_history_tables(db: &Connection) -> AdminResult<()> {
    validate(db)?;
    let n:i64=db.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('sessions','messages')",[],|r|r.get(0)).map_err(sql)?;
    if n != 2 {
        return Err(fail(
            "missing canonical history tables, use offline recovery",
        ));
    }
    db.prepare("SELECT s.id,s.row_count,s.phase,s.revision,s.todos,m.seq,m.body FROM sessions s JOIN messages m ON m.session_id=s.id LIMIT 0").map_err(sql)?;
    Ok(())
}
pub fn schema_drift_reason(path: &Path) -> AdminResult<Option<String>> {
    let file = AdminFile::new(path);
    let db = file.reader()?;
    require_history_tables(&db)?;
    if let Some(reason) = file.schema_drift_reason()? {
        return Ok(Some(reason));
    }
    for table in [
        "runtime_epoch",
        "session_admissions",
        "worker_executions",
        "conversation_search_state",
        "session_turn_leases",
        "compression_locks",
    ] {
        if !db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [table],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql)?
        {
            return Ok(Some(format!("missing {table}")));
        }
    }
    Ok(None)
}
fn apply(file: &AdminFile, backup: bool, deadline: Option<Instant>) -> AdminResult<Facts> {
    file.require_writable("schema reconciliation")?;
    let _lease = file.host()?.exclusive(file.path())?;
    if !file.host()?.holders(file.path())?.is_empty() {
        return Err(PersistenceError::contention("database held"));
    }
    let mut db = file.writer("schema reconciliation")?;
    if let Some(end) = deadline {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(PersistenceError::contention(
                "browse reconciliation deadline elapsed",
            ));
        }
        db.busy_timeout(left.min(Duration::from_millis(250)))
            .map_err(sql)?;
        db.progress_handler(1000, Some(move || Instant::now() >= end));
    }
    require_history_tables(&db)?;
    let verdict: String = db
        .query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(sql)?;
    if verdict != "ok" {
        return Err(PersistenceError::CorruptStoreError(verdict));
    }
    let saved = if backup {
        Some(file.preflight_backup()?)
    } else {
        None
    };
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql)?;
    require_history_tables(&tx)?;
    ensure_turn_clock_schema(&tx).map_err(sql)?;
    ensure_search_schema(&tx).map_err(sql)?;
    tx.prepare("SELECT runtime_generation,runtime_revision FROM sessions LIMIT 0")
        .map_err(sql)?;
    tx.prepare("SELECT admission_id,status,generation FROM session_admissions LIMIT 0")
        .map_err(sql)?;
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(PersistenceError::contention(
            "browse reconciliation deadline elapsed",
        ));
    }
    tx.commit().map_err(sql)?;
    Ok(facts(
        json!({"repaired":true,"backup":saved,"strategy":"additive_transaction"}),
    ))
}
pub fn repair_declarative_schema(file: &AdminFile, backup: bool) -> AdminResult<Facts> {
    file.require_writable("schema reconciliation")?;
    if schema_drift_reason(file.path())?.is_none() {
        return Ok(facts(json!({"repaired":true,"strategy":"already_healthy"})));
    }
    apply(file, backup, None)
}
pub fn reconcile_drift_for_browse(file: &AdminFile) -> AdminResult<bool> {
    let end = Instant::now() + Duration::from_secs_f64(BROWSE_RECONCILE_BUDGET_S);
    if schema_drift_reason(file.path())?.is_none() {
        return Ok(false);
    }
    apply(file, false, Some(end))?;
    Ok(true)
}

crate::native::failure::named! {
    BrowseBudgetExceeded: ["RuntimeError", "Exception"],
}

crate::native::patterns::compiled!(PROFILE_LABEL_PATTERN, r#"^[a-z0-9][a-z0-9_-]{0,63}$"#);

pub const BUDGET_PROGRESS_OPS: usize = 1000;
pub const BROWSE_SIBLING_POLL_S: f64 = 0.1;

crate::native::inputs::assign! {
    Report {
        set_backup_path ["backup_path"],
        set_error ["error"],
    }
}
