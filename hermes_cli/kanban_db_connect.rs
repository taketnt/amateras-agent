//! Initialization and additive migrations run together under a single writer.
use super::{kanban_db::SCHEMA_SQL, kanban_db_schedule::backfill_scheduled_deadlines};
use rusqlite::{Connection, Error, Result, TransactionBehavior};
use std::{collections::HashSet, time::Duration};
pub const DEFAULT_BUSY_TIMEOUT_MS: u64 = 120_000;
pub fn resolve_busy_timeout_ms() -> u64 {
    std::env::var("AMATERAS_KANBAN_BUSY_TIMEOUT_MS")
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .filter(|n| *n > 0 && *n <= i32::MAX as u64)
        .unwrap_or(DEFAULT_BUSY_TIMEOUT_MS)
}
thread_local! {static CHILD:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
/// Scope a synchronous dispatch. Nested callers cannot remove an outer restriction.
pub fn delegated_scope<T>(child: bool, body: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            CHILD.set(self.0);
        }
    }
    let _reset = Reset(CHILD.replace(CHILD.get() || child));
    body()
}
pub fn delegated_child() -> bool {
    CHILD.get()
        || std::env::var_os("AMATERAS_DELEGATED_CHILD_CONTEXT").is_some_and(|v| !v.is_empty())
}
pub fn check_write(db: &Connection) -> Result<()> {
    if delegated_child() || db.is_readonly(rusqlite::DatabaseName::Main)? {
        return Err(Error::InvalidParameterName(
            "Kanban mutation refused in delegated or read-only context".into(),
        ));
    }
    Ok(())
}
pub fn write_txn<T>(
    db: &mut Connection,
    allow_nested: bool,
    body: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    check_write(db)?;
    if !db.is_autocommit() {
        if !allow_nested {
            return Err(Error::InvalidParameterName(
                "nested board transaction".into(),
            ));
        }
        let save = db.savepoint()?;
        let result = body(&save)?;
        save.commit()?;
        return Ok(result);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = body(&tx)?;
    tx.commit()?;
    Ok(result)
}
const TASK_COLUMNS: &[&str] = &[
    "body TEXT",
    "assignee TEXT",
    "priority INTEGER DEFAULT 0",
    "created_by TEXT",
    "started_at INTEGER",
    "completed_at INTEGER",
    "workspace_kind TEXT NOT NULL DEFAULT 'scratch'",
    "workspace_path TEXT",
    "claim_lock TEXT",
    "claim_expires INTEGER",
    "tenant TEXT",
    "result TEXT",
    "branch_name TEXT",
    "project_id TEXT",
    "idempotency_key TEXT",
    "consecutive_failures INTEGER NOT NULL DEFAULT 0",
    "worker_pid INTEGER",
    "last_failure_error TEXT",
    "max_runtime_seconds INTEGER",
    "last_heartbeat_at INTEGER",
    "current_run_id INTEGER",
    "workflow_template_id TEXT",
    "current_step_key TEXT",
    "skills TEXT",
    "max_retries INTEGER",
    "model_override TEXT",
    "provider_override TEXT",
    "reasoning_effort TEXT",
    "goal_mode INTEGER NOT NULL DEFAULT 0",
    "goal_max_turns INTEGER",
    "completion_contract TEXT",
    "session_id TEXT",
    "block_kind TEXT",
    "block_recurrences INTEGER NOT NULL DEFAULT 0",
    "worker_started_at INTEGER",
    "scheduled_until INTEGER",
];
const NOTIFY_COLUMNS: &[&str] = &[
    "last_ping_event_id INTEGER NOT NULL DEFAULT 0",
    "notifier_profile TEXT",
    "delivery_mode TEXT NOT NULL DEFAULT 'notify'",
    "chat_type TEXT",
    "user_id_alt TEXT",
    "delivery_metadata TEXT",
];
fn migrate(db: &Connection, table: &str, columns: &[&str]) -> Result<()> {
    let mut stmt = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<HashSet<_>>>()?;
    drop(stmt);
    for col in columns {
        let name = col
            .split_ascii_whitespace()
            .next()
            .ok_or(Error::InvalidQuery)?;
        if existing.contains(name) {
            continue;
        }
        db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col}"))?;
        match name {
            "consecutive_failures" if existing.contains("spawn_failures") => db.execute_batch(
                "UPDATE tasks SET consecutive_failures=COALESCE(spawn_failures,0)",
            )?,
            "last_failure_error" if existing.contains("last_spawn_error") => {
                db.execute_batch("UPDATE tasks SET last_failure_error=last_spawn_error")?
            }
            "delivery_mode" => db.execute_batch(
                "UPDATE kanban_notify_subs SET delivery_mode='notify+wake' WHERE platform!='tui'",
            )?,
            "scheduled_until" => backfill_scheduled_deadlines(db)?,
            _ => {}
        }
    }
    Ok(())
}
pub fn init_db(db: &mut Connection) -> Result<()> {
    check_write(db)?;
    if !db.is_autocommit() {
        return Err(Error::InvalidQuery);
    }
    db.busy_timeout(Duration::from_millis(resolve_busy_timeout_ms()))?;
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=100; PRAGMA journal_size_limit=8388608; PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA cell_size_check=ON;")?;
    write_txn(db, false, |db| {
        db.execute_batch(SCHEMA_SQL)?;
        migrate(db, "task_events", &["run_id INTEGER"])?;
        migrate(db, "tasks", TASK_COLUMNS)?;
        migrate(db, "task_runs", &["worker_started_at INTEGER"])?;
        migrate(db, "kanban_notify_subs", NOTIFY_COLUMNS)?;
        db.execute_batch("CREATE INDEX IF NOT EXISTS idx_tasks_assignee_status ON tasks(assignee,status);
 CREATE INDEX IF NOT EXISTS idx_tasks_tenant ON tasks(tenant);
 CREATE INDEX IF NOT EXISTS idx_tasks_idempotency ON tasks(idempotency_key);
 CREATE INDEX IF NOT EXISTS idx_tasks_session_id ON tasks(session_id);
 CREATE INDEX IF NOT EXISTS idx_events_run ON task_events(run_id,id);
 CREATE INDEX IF NOT EXISTS idx_events_non_heartbeat ON task_events(task_id,id) WHERE kind!='heartbeat';")?;
        for (old, new) in [
            ("ready", "promoted"),
            ("priority", "reprioritized"),
            ("spawn_auto_blocked", "gave_up"),
        ] {
            db.execute("UPDATE task_events SET kind=? WHERE kind=?", [new, old])?;
        }
        let mut q =
            db.prepare("SELECT id FROM tasks WHERE status='running' AND current_run_id IS NULL")?;
        let ids = q
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>>>()?;
        drop(q);
        for id in ids {
            db.execute("INSERT INTO task_runs(task_id,profile,status,claim_lock,claim_expires,worker_pid,max_runtime_seconds,last_heartbeat_at,started_at) SELECT id,assignee,status,claim_lock,claim_expires,worker_pid,max_runtime_seconds,last_heartbeat_at,COALESCE(NULLIF(started_at,0),unixepoch()) FROM tasks WHERE id=? AND current_run_id IS NULL",[&id])?;
            if db.execute("UPDATE tasks SET current_run_id=last_insert_rowid() WHERE id=? AND current_run_id IS NULL",[id])?!=1{return Err(Error::QueryReturnedNoRows)}
        }
        Ok(())
    })
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_KANBAN_BUSY_TIMEOUT_MS",
        InputType::Integer,
        None,
    )]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RepairResult {
        status: String,
        db_path: std::path::PathBuf,
        messages: Vec<String> => [],
        post_repair_messages: Vec<String> => [],
        backup_path: Option<std::path::PathBuf> => null,
        reindexed: Vec<String> => [],
    }
}

pub const INIT_LOCK_TIMEOUT_SECONDS: f64 = 10.0;
pub const INIT_LOCK_POLL_SECONDS: f64 = 0.05;
pub const WAL_CHECKPOINT_INTERVAL_SECONDS: f64 = 300.0;
pub const BUSY_MAX_RETRIES: usize = 5;
pub const BUSY_RETRY_MIN_S: f64 = 0.020;
pub const BUSY_RETRY_MAX_S: f64 = 0.150;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        archived,
    }
    Raw {
        archived,
    }
}

crate::native::inputs::required! {
    IdCol {
        pk,
        type_field ["type"],
    }
    Lei {
        type_field ["type"],
    }
    Row {
        assignee,
        claim_expires,
        claim_lock,
        id,
        last_heartbeat_at,
        max_runtime_seconds,
        name,
        started_at,
        worker_pid,
    }
}

crate::native::inputs::checks! {
    Meta {
        has_archived ["archived"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrades_once_and_rolls_back() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE tasks(id TEXT PRIMARY KEY,title TEXT,status TEXT,created_at INTEGER,spawn_failures INTEGER);
 INSERT INTO tasks VALUES('a','task','running',1,3);")?;
        init_db(&mut db)?;
        init_db(&mut db)?;
        assert_eq!(
            db.query_row("SELECT consecutive_failures FROM tasks", [], |r| r
                .get::<_, i64>(0))?,
            3
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM task_runs", [], |r| r.get::<_, i64>(0))?,
            1
        );
        assert!(delegated_scope(true, || delegated_scope(false, || check_write(&db))).is_err());
        db.execute_batch("BEGIN")?;
        assert!(write_txn(&mut db, true, |db| {
            db.execute("DELETE FROM tasks", [])?;
            Err::<(), _>(Error::InvalidQuery)
        })
        .is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM tasks", [], |r| r.get::<_, i64>(0))?,
            1
        );
        db.execute_batch("ROLLBACK")
    }
}
