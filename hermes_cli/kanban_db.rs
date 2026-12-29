//! Board schema and task-scoped transactions. No network, worker spawn or automatic inference.
use super::{
    kanban_constants::DEFAULT_FAILURE_LIMIT, kanban_db_connect::write_txn,
    kanban_db_schedule::wake_due_scheduled,
};
use rusqlite::{params, types::ValueRef, Connection, OptionalExtension, Result, Row};
use serde_json::{json, Value};
pub const KANBAN_ATTACHMENT_MAX_BYTES: usize = 25 * 1024 * 1024;
pub const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS tasks (
id                   TEXT PRIMARY KEY,
title                TEXT NOT NULL,
body                 TEXT,
assignee             TEXT,
status               TEXT NOT NULL,
priority             INTEGER DEFAULT 0,
created_by           TEXT,
created_at           INTEGER NOT NULL,
started_at           INTEGER,
completed_at         INTEGER,
workspace_kind       TEXT NOT NULL DEFAULT 'scratch',
workspace_path       TEXT,
branch_name          TEXT,
project_id           TEXT,
claim_lock           TEXT,
claim_expires        INTEGER,
tenant               TEXT,
result               TEXT,
idempotency_key      TEXT,
consecutive_failures INTEGER NOT NULL DEFAULT 0,
worker_pid           INTEGER,
worker_started_at    INTEGER,
last_failure_error   TEXT,
max_runtime_seconds  INTEGER,
last_heartbeat_at    INTEGER,
current_run_id       INTEGER,
workflow_template_id TEXT,
current_step_key     TEXT,
skills               TEXT,
model_override       TEXT,
provider_override    TEXT,
reasoning_effort     TEXT,
max_retries          INTEGER,
goal_mode            INTEGER NOT NULL DEFAULT 0,
goal_max_turns       INTEGER,
session_id           TEXT,
block_kind           TEXT,
block_recurrences    INTEGER NOT NULL DEFAULT 0,
scheduled_until      INTEGER
);
CREATE TABLE IF NOT EXISTS task_links (
parent_id  TEXT NOT NULL,
child_id   TEXT NOT NULL,
PRIMARY KEY (parent_id, child_id)
);
CREATE TABLE IF NOT EXISTS task_comments (
id         INTEGER PRIMARY KEY AUTOINCREMENT,
task_id    TEXT NOT NULL,
author     TEXT NOT NULL,
body       TEXT NOT NULL,
created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS task_events (
id         INTEGER PRIMARY KEY AUTOINCREMENT,
task_id    TEXT NOT NULL,
run_id     INTEGER,
kind       TEXT NOT NULL,
payload    TEXT,
created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS task_runs (
id                  INTEGER PRIMARY KEY AUTOINCREMENT,
task_id             TEXT NOT NULL,
profile             TEXT,
step_key            TEXT,
status              TEXT NOT NULL,
claim_lock          TEXT,
claim_expires       INTEGER,
worker_pid          INTEGER,
worker_started_at   INTEGER,
max_runtime_seconds INTEGER,
last_heartbeat_at   INTEGER,
started_at          INTEGER NOT NULL,
ended_at            INTEGER,
outcome             TEXT,
summary             TEXT,
metadata            TEXT,
error               TEXT
);
CREATE TABLE IF NOT EXISTS task_attachments (
id           INTEGER PRIMARY KEY AUTOINCREMENT,
task_id      TEXT NOT NULL,
filename     TEXT NOT NULL,
stored_path  TEXT NOT NULL,
content_type TEXT,
size         INTEGER NOT NULL DEFAULT 0,
uploaded_by  TEXT,
created_at   INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS kanban_notify_subs (
task_id       TEXT NOT NULL,
platform      TEXT NOT NULL,
chat_id       TEXT NOT NULL,
thread_id     TEXT NOT NULL DEFAULT '',
user_id       TEXT,
user_id_alt   TEXT,
chat_type     TEXT,
notifier_profile TEXT,
delivery_mode TEXT NOT NULL DEFAULT 'notify',
delivery_metadata TEXT,
created_at    INTEGER NOT NULL,
last_event_id INTEGER NOT NULL DEFAULT 0,
last_ping_event_id INTEGER NOT NULL DEFAULT 0,
PRIMARY KEY (task_id, platform, chat_id, thread_id)
);
CREATE INDEX IF NOT EXISTS idx_tasks_status          ON tasks(status);
CREATE INDEX IF NOT EXISTS idx_links_child           ON task_links(child_id);
CREATE INDEX IF NOT EXISTS idx_links_parent          ON task_links(parent_id);
CREATE INDEX IF NOT EXISTS idx_comments_task         ON task_comments(task_id, created_at);
CREATE INDEX IF NOT EXISTS idx_events_task           ON task_events(task_id, created_at);
CREATE INDEX IF NOT EXISTS idx_runs_task             ON task_runs(task_id, started_at);
CREATE INDEX IF NOT EXISTS idx_runs_status           ON task_runs(status);
CREATE INDEX IF NOT EXISTS idx_attachments_task      ON task_attachments(task_id, created_at);
CREATE INDEX IF NOT EXISTS idx_notify_task           ON kanban_notify_subs(task_id);
"#;
pub(crate) fn text(r: &Row<'_>, k: &str) -> Result<String> {
    Ok(match r.get_ref(k)? {
        ValueRef::Blob(s) | ValueRef::Text(s) => String::from_utf8_lossy(s).into_owned(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Null => String::new(),
    })
}
#[derive(Debug, PartialEq)]
pub struct Event {
    pub id: i64,
    pub task_id: String,
    pub kind: String,
    pub payload: Value,
    pub created_at: i64,
    pub run_id: Option<i64>,
}
impl Event {
    pub fn from_row(r: &Row<'_>) -> Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            task_id: text(r, "task_id")?,
            kind: text(r, "kind")?,
            payload: serde_json::from_str(&text(r, "payload")?).unwrap_or_default(),
            created_at: text(r, "created_at")?.parse().unwrap_or_default(),
            run_id: r.get("run_id")?,
        })
    }
}
pub fn list_events(db: &Connection, id: &str) -> Result<Vec<Event>> {
    let mut stmt =
        db.prepare("SELECT * FROM task_events WHERE task_id=? ORDER BY created_at,id")?;
    let rows = stmt.query_map([id], Event::from_row)?;
    rows.collect()
}
pub(crate) fn append_event(
    db: &Connection,
    id: &str,
    kind: &str,
    payload: Option<Value>,
    run: Option<i64>,
    now: i64,
) -> Result<()> {
    db.execute(
        "INSERT INTO task_events(task_id,run_id,kind,payload,created_at) VALUES(?,?,?,?,?)",
        params![id, run, kind, payload.map(|p| p.to_string()), now],
    )?;
    Ok(())
}
#[derive(Debug, PartialEq)]
pub struct Comment {
    pub id: i64,
    pub task_id: String,
    pub author: String,
    pub body: String,
    pub created_at: i64,
}
impl Comment {
    fn from_row(r: &Row<'_>) -> Result<Self> {
        Ok(Self {
            id: r.get("id")?,
            task_id: text(r, "task_id")?,
            author: text(r, "author")?,
            body: text(r, "body")?,
            created_at: r.get("created_at")?,
        })
    }
}
pub fn list_comments(db: &Connection, id: &str) -> Result<Vec<Comment>> {
    let mut stmt =
        db.prepare("SELECT * FROM task_comments WHERE task_id=? ORDER BY created_at,id")?;
    let rows = stmt.query_map([id], Comment::from_row)?;
    rows.collect()
}
pub fn list_comments_after(db: &Connection, id: &str, after: i64) -> Result<Vec<Comment>> {
    let mut stmt =
        db.prepare("SELECT * FROM task_comments WHERE task_id=? AND id>? ORDER BY id")?;
    let rows = stmt.query_map(params![id, after], Comment::from_row)?;
    rows.collect()
}
pub fn add_comment(
    db: &mut Connection,
    id: &str,
    author: &str,
    body: &str,
    now: i64,
) -> Result<i64> {
    if author.trim().is_empty() || body.trim().is_empty() {
        return Err(rusqlite::Error::InvalidParameterName(
            "empty author or body".into(),
        ));
    }
    write_txn(db, true, |db| {
        db.query_row("SELECT 1 FROM tasks WHERE id=?", [id], |_| Ok(()))?;
        db.execute(
            "INSERT INTO task_comments(task_id,author,body,created_at) VALUES(?,?,?,?)",
            params![id, author.trim(), body.trim(), now],
        )?;
        let row = db.last_insert_rowid();
        append_event(
            db,
            id,
            "commented",
            Some(json!({"author":author,"len":body.chars().count()})),
            None,
            now,
        )?;
        Ok(row)
    })
}
fn latest(db: &Connection, id: &str, sql: &str) -> Result<Value> {
    Ok(db
        .query_row(sql, [id], |row| text(row, "payload"))
        .optional()?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}
fn has_sticky_block(db: &Connection, id: &str) -> Result<bool> {
    if db.query_row("SELECT kind FROM task_events WHERE task_id=? AND kind IN ('blocked','unblocked') ORDER BY id DESC LIMIT 1",[id],|r|text(r,"kind")).optional()?.as_deref()==Some("blocked"){return Ok(true)}
    let p=latest(db,id,"SELECT payload FROM task_events WHERE task_id=?1 AND kind='gave_up' AND id>COALESCE((SELECT MAX(id) FROM task_events WHERE task_id=?1 AND kind='unblocked'),0) ORDER BY id DESC LIMIT 1")?;
    Ok(match &p["sticky"] {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
        Value::String(v) => !v.is_empty(),
    })
}
fn resume_status(db: &Connection, id: &str) -> Result<&'static str> {
    let p=latest(db,id,"SELECT payload FROM task_events WHERE task_id=? AND kind IN ('blocked','block_loop_detected','dependency_wait','gave_up','unblocked','changes_requested','review_reopened','status','reclaimed','stale','timed_out','crashed','spawn_failed','rate_limited') ORDER BY id DESC LIMIT 1")?;
    Ok(
        if ["resume_status", "retry_status", "source_status"]
            .iter()
            .any(|k| p[*k] == "review")
        {
            "review"
        } else {
            "ready"
        },
    )
}
pub fn recompute_ready(db: &mut Connection, now: i64, failure_limit: Option<i64>) -> Result<usize> {
    super::kanban_db_connect::check_write(db)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut n = wake_due_scheduled(&tx, now)?;
    let tasks = {
        let mut stmt=tx.prepare("SELECT id,status,COALESCE(consecutive_failures,0),COALESCE(max_retries,?1) FROM tasks WHERE status IN ('todo','blocked')")?;
        let rows = stmt.query_map([failure_limit.unwrap_or(DEFAULT_FAILURE_LIMIT)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>>>()?
    };
    for (id, status, failures, limit) in tasks {
        if status == "blocked" && (failures >= limit || has_sticky_block(&tx, &id)?) {
            continue;
        }
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM tasks t JOIN task_links l ON t.id=l.parent_id WHERE l.child_id=? AND t.status NOT IN ('done','archived'))",[&id],|r|r.get::<_,bool>(0))?{continue}
        let to = resume_status(&tx, &id)?;
        if tx.execute(
            "UPDATE tasks SET status=? WHERE id=? AND status=?",
            params![to, id, status],
        )? == 1
        {
            append_event(
                &tx,
                &id,
                "promoted",
                (to != "ready").then(|| json!({"status":to})),
                None,
                now,
            )?;
            n += 1;
        }
    }
    tx.commit()?;
    Ok(n)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_block_and_retry_budget_survive_ticks() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        super::super::kanban_db_connect::init_db(&mut db)?;
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at,consecutive_failures) VALUES ('a','held','blocked',0,0),('b','tired','blocked',0,2),('c','review','todo',0,0)")?;
        append_event(&db, "a", "blocked", None, None, 1)?;
        append_event(
            &db,
            "c",
            "stale",
            Some(json!({"retry_status":"review"})),
            None,
            1,
        )?;
        assert_eq!(recompute_ready(&mut db, 2, None)?, 1);
        assert_eq!(recompute_ready(&mut db, 3, None)?, 0);
        assert_eq!(list_events(&db, "c")?[1].payload["status"], "review");
        let first = add_comment(&mut db, "b", " user ", " 1 ", 4)?;
        add_comment(&mut db, "b", "user", "2", 4)?;
        assert_eq!(list_comments_after(&db, "b", first)?[0].body, "2");
        Ok(())
    }
}
