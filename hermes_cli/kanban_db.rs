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
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_BOARD", InputType::Text, None),
        Input::new(
            "AMATERAS_KANBAN_CLAIM_TTL_SECONDS",
            InputType::Integer,
            None,
        ),
        Input::new(
            "AMATERAS_KANBAN_CRASH_GRACE_SECONDS",
            InputType::Integer,
            None,
        ),
        Input::new("AMATERAS_KANBAN_HOME", InputType::Text, None),
        Input::new(
            "AMATERAS_KANBAN_RATE_LIMIT_COOLDOWN_SECONDS",
            InputType::Integer,
            None,
        ),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Task {
        id: String,
        title: String,
        body: Option<String>,
        assignee: Option<String>,
        status: String,
        priority: i64,
        created_by: Option<String>,
        created_at: Option<i64>,
        started_at: Option<i64>,
        completed_at: Option<i64>,
        workspace_kind: String,
        workspace_path: Option<String>,
        claim_lock: Option<String>,
        claim_expires: Option<i64>,
        tenant: Option<String>,
        branch_name: Option<String> => null,
        project_id: Option<String> => null,
        result: Option<String> => null,
        idempotency_key: Option<String> => null,
        consecutive_failures: i64 => 0,
        worker_pid: Option<i64> => null,
        last_failure_error: Option<String> => null,
        max_runtime_seconds: Option<i64> => null,
        last_heartbeat_at: Option<i64> => null,
        current_run_id: Option<i64> => null,
        workflow_template_id: Option<String> => null,
        current_step_key: Option<String> => null,
        skills: Option<Vec<serde_json::Value>> => null,
        model_override: Option<String> => null,
        provider_override: Option<String> => null,
        reasoning_effort: Option<String> => null,
        max_retries: Option<i64> => null,
        goal_mode: bool => false,
        goal_max_turns: Option<i64> => null,
        session_id: Option<String> => null,
        block_kind: Option<String> => null,
        block_recurrences: i64 => 0,
        completion_contract: Option<String> => null,
        scheduled_until: Option<i64> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Run {
        id: i64,
        task_id: String,
        profile: Option<String>,
        step_key: Option<String>,
        status: String,
        claim_lock: Option<String>,
        claim_expires: Option<i64>,
        worker_pid: Option<i64>,
        max_runtime_seconds: Option<i64>,
        last_heartbeat_at: Option<i64>,
        started_at: i64,
        ended_at: Option<i64>,
        outcome: Option<String>,
        summary: Option<String>,
        metadata: Option<serde_json::Map<String, serde_json::Value>>,
        error: Option<String>,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    Comment {
        id,
        task_id,
        author,
        body,
        created_at,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Attachment {
        id: i64,
        task_id: String,
        filename: String,
        stored_path: String,
        content_type: Option<String>,
        size: i64,
        uploaded_by: Option<String>,
        created_at: i64,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    Event {
        id,
        task_id,
        kind,
        payload,
        created_at,
        run_id => null,
    }
}

crate::native::failure::named! {
    AttachmentTooLarge: ["ValueError", "Exception"],
    ArtifactPreservationError: ["RuntimeError", "Exception"],
}

pub const ORDERED_TASK_EMPTY_IS_NULL_COLUMNS: &[&str] = &[
    "model_override",
    "provider_override",
    "reasoning_effort",
    "goal_max_turns",
    "block_kind",
];

pub const ORDERED_TASK_EPOCH_COLUMNS: &[&str] = &[
    "created_at",
    "started_at",
    "completed_at",
    "claim_expires",
    "last_heartbeat_at",
    "scheduled_until",
];

pub const ORDERED_TASK_OPTIONAL_COLUMNS: &[&str] = &[
    "branch_name",
    "project_id",
    "tenant",
    "result",
    "idempotency_key",
    "worker_pid",
    "max_runtime_seconds",
    "current_run_id",
    "workflow_template_id",
    "current_step_key",
    "max_retries",
    "session_id",
    "completion_contract",
];

pub const ORDERED_TICK_ACTIVITY_FIELDS: &[&str] = &[
    "spawned",
    "reclaimed",
    "promoted",
    "reconciled_orphans",
    "reaped_terminal_workers",
    "crashed",
    "stale",
    "timed_out",
    "auto_blocked",
    "rate_limited",
    "auto_assigned_default",
    "respawn_guarded",
    "skipped_per_profile_capped",
    "skipped_unassigned",
    "skipped_nonspawnable",
];

crate::native::patterns::compiled!(BOARD_SLUG_PATTERN, r#"^[a-z0-9][a-z0-9\-_]{0,63}$"#);

crate::native::patterns::compiled!(TASK_ID_PROSE_PATTERN, r#"\bt_[a-f0-9]{8,}\b"#);

crate::native::inputs::fields! {
    Metadata {
        artifacts,
    }
    Payload {
        source_status,
    }
}

pub const DEFAULT_CLAIM_HEARTBEAT_MAX_STALE_SECONDS: usize = 60 * 60;
pub const RECLAIM_DEFER_GRACE_SECONDS: usize = 120;
pub const DEFAULT_CRASH_GRACE_SECONDS: usize = 30;
pub const KANBAN_RATE_LIMIT_EXIT_CODE: usize = 75;

crate::native::inputs::fields! {
    @module runtime_inputs;
    ClaimedPayload {
        source_status,
    }
}

crate::native::inputs::required! {
    Arow {
        profile,
    }
    ChangesRun {
        id,
    }
    Child {
        current_run_id,
        status,
    }
    CurRow {
        status,
    }
    Event {
        kind,
    }
    Existing {
        assignee,
        body,
        title,
    }
    Metadata {
        artifacts,
    }
    OldestRow {
        ts,
    }
    RequestedEvent {
        payload,
    }
    Row {
        assignee,
        claim_lock,
        consecutive_failures,
        created_at,
        current_run_id,
        cursor,
        id,
        kind,
        last_heartbeat_at,
        max_retries,
        metadata,
        n,
        outcome,
        owner_id,
        payload,
        result,
        started_at,
        status,
        summary,
        task_id,
        title,
        worker_pid,
        worker_started_at,
    }
    Run {
        id,
    }
    Stale {
        current_run_id,
    }
    TaskRow {
        assignee,
        current_run_id,
        status,
    }
    Trip {
        payload,
    }
    Trow {
        assignee,
        claim_lock,
        current_run_id,
        current_step_key,
        max_runtime_seconds,
        model_override,
        status,
        worker_pid,
        worker_started_at,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Handoff {
        implementer,
    }
    Termination {
        termination_attempted,
    }
    Updated {
        artifacts,
    }
}

crate::native::inputs::edits! {
    Metadata {
        pop_staged_artifacts remove ["_staged_artifacts"] => [],
    }
}

crate::native::inputs::assign! {
    Metadata {
        set_artifacts ["artifacts"],
        set_staged_artifacts ["_staged_artifacts"],
    }
    Payload {
        set_implementer ["implementer"],
        set_limit ["limit"],
        set_rekind_reason ["rekind_reason"],
        set_requested_kind ["requested_kind"],
        set_verified_cards ["verified_cards"],
    }
    Updated {
        set_artifacts ["artifacts"],
    }
}

crate::native::inputs::checks! {
    ClaimedPayload {
        source_status_is_not_review ["source_status"] ne => "review",
    }
    Termination {
        has_termination_attempted ["termination_attempted"] truthy,
    }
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

/// Copy the routing metadata and start at the child's current event cursor.
pub(super) fn inherit_notify_subs(
    db: &Connection,
    child: &str,
    parents: &[String],
    now: i64,
) -> Result<()> {
    super::kanban_db_connect::check_write(db)?;
    for parent in parents.iter().filter(|s| !s.is_empty()) {
        db.execute("INSERT OR IGNORE INTO kanban_notify_subs(task_id,platform,chat_id,thread_id,user_id,user_id_alt,
            chat_type,notifier_profile,delivery_mode,delivery_metadata,created_at,last_event_id)
            SELECT ?1,platform,chat_id,thread_id,user_id,user_id_alt,COALESCE(chat_type,'dm'),notifier_profile,
            COALESCE(delivery_mode,'notify'),delivery_metadata,?2,(SELECT COALESCE(MAX(id),0) FROM task_events WHERE task_id=?1)
            FROM kanban_notify_subs WHERE task_id=?3", params![child,now,parent])?;
    }
    Ok(())
}

fn normalize_model(
    model: Option<&str>,
    provider: Option<&str>,
) -> std::result::Result<(Option<String>, Option<String>), String> {
    let clean = |s: Option<&str>| {
        s.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let pair = (clean(model), clean(provider));
    if pair.0.is_none() && pair.1.is_some() {
        return Err("provider_override requires a model_override".into());
    }
    Ok(pair)
}

fn task_skills(value: &Value) -> std::result::Result<Option<Vec<String>>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let mut names = Vec::new();
    let tools = crate::tools::toolsets::Toolsets::builtin().get_toolset_names();
    let mut invalid = Vec::new();
    for raw in value.as_array().ok_or("expected skill list")? {
        let name = raw.as_str().ok_or("expected skill name")?.trim();
        if name.contains(',') {
            return Err(format!("skill name cannot contain comma: {name}"));
        }
        if tools.contains(&name.to_lowercase()) {
            invalid.push(name);
        } else if !name.is_empty() && !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    }
    if !invalid.is_empty() {
        return Err(format!(
            "toolset names cannot be used as skills: {}",
            invalid.join(", ")
        ));
    }
    Ok(Some(names))
}

fn creation_project(db: &Connection, input: &Value) -> std::result::Result<Option<Value>, String> {
    let meta = &input["board_meta"];
    let board_id = meta["project_id"].as_str().map(str::trim);
    let key = input["project_id"]
        .as_str()
        .or_else(|| {
            if input["workspace_kind"] == "scratch" {
                None
            } else {
                board_id
            }
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(key) = key else { return Ok(None) };
    let owner = meta["project_profile"]
        .as_str()
        .filter(|s| !s.is_empty() && Some(key) == board_id);
    let home = crate::amateras_constants::get_amateras_home()?;
    let project = super::projects_db::lookup_for(&home, owner, key).map_err(|e| e.to_string())?;
    if project.is_some() {
        return Ok(project);
    }
    if let Some(owner) = owner {
        return Err(format!("project {key} unavailable in profile {owner}"));
    }
    if let Some(id) = input["project_source_task_id"].as_str() {
        let source = super::kanban_db_context::rows(
            db,
            "SELECT id,project_id,workspace_kind,workspace_path,branch_name FROM tasks WHERE id=?",
            [id],
        )
        .map_err(|e| e.to_string())?
        .pop();
        if let Some(task) = source {
            return Ok(super::kanban_db_project_link::project_from_source_task(
                &task,
                key,
                input["workspace_kind"].as_str(),
                input["workspace_path"].as_str(),
            )
            .map(|(p, _)| p));
        }
    }
    Ok(None)
}

/// Create a task, its initial events, dependencies and subscriptions as a single write.
pub fn create_task(
    db: &mut Connection,
    input: &Value,
    now: i64,
) -> std::result::Result<String, String> {
    let s = |k: &str| input[k].as_str();
    let contract = super::kanban_pr_acceptance::validate_contract(s("completion_contract"))?;
    let (model, provider) = normalize_model(s("model_override"), s("provider_override"))?;
    let effort = s("reasoning_effort")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    if let Some(v) = effort.as_deref() {
        if !matches!(
            v,
            "none"
                | "minimal"
                | "low"
                | "medium"
                | "high"
                | "xhigh"
                | "max"
                | "ultra"
                | "persistent"
        ) {
            return Err(format!("invalid reasoning effort: {v}"));
        }
    }
    let title = s("title").unwrap_or_default().trim();
    if title.is_empty() {
        return Err("title is required".into());
    }
    let initial = s("initial_status").unwrap_or("running");
    if !super::kanban_constants::VALID_INITIAL_STATUSES.contains(&initial) {
        return Err("invalid initial_status".into());
    }
    let mut kind = s("workspace_kind").unwrap_or("scratch");
    if !matches!(kind, "scratch" | "dir" | "worktree") {
        return Err("invalid workspace_kind".into());
    }
    let branch = s("branch_name").map(str::trim).filter(|s| !s.is_empty());
    if branch.is_some() && kind != "worktree" {
        return Err("branch_name is only valid for worktree workspaces".into());
    }
    let project = creation_project(db, input)?.unwrap_or(Value::Null);
    let project_id = project["id"].as_str();
    let primary = project["primary_path"].as_str().filter(|s| !s.is_empty());
    if kind == "scratch" && primary.is_some() {
        kind = "worktree";
    }
    let parents: Vec<String> = input["parents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let assignee = s("assignee").map(str::trim).map(str::to_lowercase);
    let skills = task_skills(&input["skills"])?;
    let skills_json = skills.as_ref().map(|list| json!(list).to_string());
    let key = s("idempotency_key").filter(|s| !s.is_empty());
    let creator = s("creator_task_id");
    let goal = input["goal_mode"] == true;
    write_txn(db, true, |db| {
        if let Some(key) = key {
            if let Some(id) = db.query_row(
                "SELECT id FROM tasks WHERE idempotency_key=? AND status!='archived' ORDER BY created_at DESC LIMIT 1",
                [key], |r| r.get::<_, String>(0),
            ).optional()? {
                return Ok(id);
            }
        }
        let (status, tenant) = super::kanban_db_graph::initial_task_state(
            db, &parents, initial, input["triage"] == true, s("tenant"),
        ).map_err(rusqlite::Error::InvalidParameterName)?;
        let mut id = String::new();
        for _ in 0..2 {
            id = db.query_row("SELECT 't_' || lower(hex(randomblob(4)))", [], |r| r.get(0))?;
            if !db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?)", [&id], |r| r.get::<_,bool>(0))? {
                break;
            }
        }
        let path = s("workspace_path").map(str::to_owned).or_else(|| {
            if let ("worktree", Some(repo)) = (kind, primary) {
                return Some(std::path::Path::new(repo).join(".worktrees").join(&id).to_string_lossy().into_owned());
            }
            input["board_meta"]["default_workdir"].as_str()
                .filter(|p| !p.is_empty() && kind != "scratch").map(str::to_owned)
        });
        let branch = branch.map(str::to_owned).or_else(|| {
            (kind == "worktree" && project_id.is_some())
                .then(|| super::projects_db::branch_name_for(&project, &id, title))
        });
        db.execute("INSERT INTO tasks(
            id,title,body,assignee,status,priority,created_by,created_at,workspace_kind,workspace_path,
            branch_name,project_id,tenant,idempotency_key,max_runtime_seconds,skills,max_retries,
            model_override,provider_override,reasoning_effort,goal_mode,goal_max_turns,session_id,completion_contract)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![id,title,s("body"),assignee,status,input["priority"].as_i64().unwrap_or(0),
                s("created_by"),now,kind,path,branch,project_id,tenant,key,input["max_runtime_seconds"].as_i64(),
                skills_json,input["max_retries"].as_i64(),model,provider,effort,goal,input["goal_max_turns"].as_i64(),
                s("session_id"),contract])?;
        for parent in &parents {
            db.execute("INSERT OR IGNORE INTO task_links(parent_id,child_id) VALUES(?,?)", [parent,&id])?;
        }
        append_event(db, &id, "created", Some(json!({
            "assignee":assignee,"status":status,"parents":parents,"creator_task_id":creator,"tenant":tenant,
            "workspace_kind":kind,"workspace_path":path,"branch_name":branch,"project_id":project_id,
            "skills":skills.as_ref().filter(|v|!v.is_empty()),"goal_mode":goal.then_some(true),
            "model_override":model,"provider_override":provider
        })), None, now)?;
        if status == "blocked" {
            append_event(db,&id,"blocked",Some(json!({"reason":"initial_status","status":"blocked",
                "actor":s("created_by").filter(|s|!s.is_empty()).unwrap_or("user")})),None,now)?;
        } else if status == "todo" {
            for parent in &parents {
                if db.query_row("SELECT status NOT IN ('done','archived') FROM tasks WHERE id=?", [parent], |r|r.get::<_,bool>(0))? {
                    append_event(db,&id,"dependency_wait",Some(json!({"reason":"parent_not_done","parent":parent})),None,now)?;
                    break;
                }
            }
        }
        super::kanban_db_graph::inherit_creator_origin(db,&id,creator,now)?;
        inherit_notify_subs(db,&id,&parents,now)?;
        Ok(id)
    }).map_err(|e|e.to_string())
}

fn would_cycle(db: &Connection, parent_id: &str, child_id: &str) -> Result<bool> {
    // UNION deduplicates visited nodes even if an older board already has cycles.
    db.query_row(
        "WITH RECURSIVE descendants(id) AS (
        SELECT ?1 UNION SELECT links.child_id FROM task_links links
        JOIN descendants d ON links.parent_id=d.id
    ) SELECT EXISTS(SELECT 1 FROM descendants WHERE id=?2)",
        [child_id, parent_id],
        |r| r.get(0),
    )
}

/// Add an edge atomically, returning true only for a ready -> todo transition.
/// A running child may acquire a dependency only from its own current run.
pub fn link_tasks(
    db: &mut Connection,
    parent_id: &str,
    child_id: &str,
    expected_child_run_id: Option<i64>,
    now: i64,
) -> std::result::Result<bool, String> {
    if parent_id == child_id {
        return Err("a task cannot depend on itself".into());
    }
    let sql_err = |e: rusqlite::Error| e.to_string();
    super::kanban_db_connect::check_write(db).map_err(sql_err)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sql_err)?;
    let parent = tx
        .query_row("SELECT status FROM tasks WHERE id=?", [parent_id], |r| {
            text(r, "status")
        })
        .optional()
        .map_err(sql_err)?;
    let child = tx
        .query_row(
            "SELECT status,current_run_id FROM tasks WHERE id=?",
            [child_id],
            |r| Ok((text(r, "status")?, r.get::<_, Option<i64>>(1)?)),
        )
        .optional()
        .map_err(sql_err)?;
    let (parent_status, (status, current_run_id)) = match (parent, child) {
        (Some(p), Some(c)) => (p, c),
        (None, None) => return Err(format!("unknown task(s): {parent_id}, {child_id}")),
        (None, _) => return Err(format!("unknown task(s): {parent_id}")),
        (_, None) => return Err(format!("unknown task(s): {child_id}")),
    };
    if status == "running"
        && (expected_child_run_id.is_none() || expected_child_run_id != current_run_id)
    {
        return Err(format!(
            "cannot link {parent_id} -> {child_id}: child is already running"
        ));
    }
    if would_cycle(&tx, parent_id, child_id).map_err(sql_err)? {
        return Err(format!(
            "linking {parent_id} -> {child_id} would create a cycle"
        ));
    }
    tx.execute(
        "INSERT OR IGNORE INTO task_links(parent_id,child_id) VALUES(?,?)",
        [parent_id, child_id],
    )
    .map_err(sql_err)?;
    let gated = !matches!(parent_status.as_str(), "done" | "archived")
        && tx
            .execute(
                "UPDATE tasks SET status='todo' WHERE id=? AND status='ready'",
                [child_id],
            )
            .map_err(sql_err)?
            == 1;
    if gated {
        append_event(
            &tx,
            child_id,
            "dependency_wait",
            Some(json!({"reason":"parent_not_done","demoted":true,"parent":parent_id})),
            None,
            now,
        )
        .map_err(sql_err)?;
    }
    append_event(
        &tx,
        child_id,
        "linked",
        Some(json!({"parent":parent_id,"child":child_id})),
        None,
        now,
    )
    .map_err(sql_err)?;
    // Late links inherit routing only, never the parent's session or historical events.
    inherit_notify_subs(&tx, child_id, &[parent_id.to_owned()], now).map_err(sql_err)?;
    tx.commit().map_err(sql_err)?;
    Ok(gated)
}

pub fn unlink_tasks(
    db: &mut Connection,
    parent_id: &str,
    child_id: &str,
    now: i64,
) -> Result<bool> {
    let removed = write_txn(db, false, |db| {
        let deleted = db.execute(
            "DELETE FROM task_links WHERE parent_id=? AND child_id=?",
            [parent_id, child_id],
        )? > 0;
        if deleted {
            append_event(
                db,
                child_id,
                "unlinked",
                Some(json!({"parent":parent_id,"child":child_id})),
                None,
                now,
            )?;
        }
        Ok(deleted)
    })?;
    if removed {
        recompute_ready(db, now, None)?;
    }
    Ok(removed)
}

pub fn parent_ids(db: &Connection, task_id: &str) -> Result<Vec<String>> {
    let mut st =
        db.prepare("SELECT parent_id FROM task_links WHERE child_id=? ORDER BY parent_id")?;
    let rows = st.query_map([task_id], |r| r.get(0))?;
    rows.collect()
}
pub fn child_ids(db: &Connection, task_id: &str) -> Result<Vec<String>> {
    let mut st =
        db.prepare("SELECT child_id FROM task_links WHERE parent_id=? ORDER BY child_id")?;
    let rows = st.query_map([task_id], |r| r.get(0))?;
    rows.collect()
}

#[cfg(test)]
mod dependency_tests {
    use super::*;
    fn board() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        super::super::kanban_db_connect::init_db(&mut db).unwrap();
        db.execute_batch(
            "INSERT INTO tasks(id,title,status,current_run_id,created_at) VALUES
            ('a','A','ready',NULL,1),('b','B','ready',NULL,1),('c','C','ready',NULL,1),
            ('x','X','running',41,1),('d','D','done',NULL,1),('z','Z','archived',NULL,1);",
        )
        .unwrap();
        db
    }
    #[test]
    fn dependencies_demote_once_and_restore_after_last_parent() {
        let mut db = board();
        assert!(link_tasks(&mut db, "b", "c", None, 1).unwrap());
        assert!(!link_tasks(&mut db, "a", "c", None, 2).unwrap());
        assert!(!link_tasks(&mut db, "a", "c", None, 3).unwrap());
        assert_eq!(parent_ids(&db, "c").unwrap(), vec!["a", "b"]);
        assert_eq!(child_ids(&db, "b").unwrap(), vec!["c"]);
        let events = list_events(&db, "c").unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(
            events[0].payload,
            json!({"reason":"parent_not_done","demoted":true,"parent":"b"})
        );
        assert!(unlink_tasks(&mut db, "a", "c", 4).unwrap());
        assert_eq!(
            list_events(&db, "c").unwrap().last().unwrap().kind,
            "unlinked"
        );
        assert!(unlink_tasks(&mut db, "b", "c", 5).unwrap());
        assert!(!unlink_tasks(&mut db, "b", "c", 6).unwrap());
        assert_eq!(
            list_events(&db, "c").unwrap().last().unwrap().kind,
            "promoted"
        );
        assert!(!link_tasks(&mut db, "d", "c", None, 7).unwrap());
        assert!(!link_tasks(&mut db, "z", "c", None, 8).unwrap());
    }
    #[test]
    fn guard_cycle_run_and_scope() {
        let mut db = board();
        assert!(link_tasks(&mut db, "a", "a", None, 1).is_err());
        assert_eq!(
            link_tasks(&mut db, "missing", "other", None, 1).unwrap_err(),
            "unknown task(s): missing, other"
        );
        link_tasks(&mut db, "a", "b", None, 1).unwrap();
        link_tasks(&mut db, "b", "c", None, 2).unwrap();
        assert!(link_tasks(&mut db, "c", "a", None, 3)
            .unwrap_err()
            .contains("cycle"));
        assert!(parent_ids(&db, "a").unwrap().is_empty());
        for run in [None, Some(40)] {
            assert!(link_tasks(&mut db, "a", "x", run, 4).is_err());
        }
        assert!(!link_tasks(&mut db, "a", "x", Some(41), 5).unwrap());
        super::super::kanban_db_connect::delegated_scope(true, || {
            assert!(link_tasks(&mut db, "b", "x", Some(41), 6).is_err());
            assert!(unlink_tasks(&mut db, "a", "x", 7).is_err());
        });
        assert_eq!(parent_ids(&db, "x").unwrap(), vec!["a"]);
    }
    #[test]
    fn inherit_delivery_without_replaying_history() {
        let mut db = board();
        db.execute_batch(
            "INSERT INTO kanban_notify_subs(task_id,platform,chat_id,thread_id,user_id,user_id_alt,
            chat_type,notifier_profile,delivery_mode,delivery_metadata,created_at)
            VALUES('a','slack','room','thread','u','alt','dm','profile','notify+wake','data',0);",
        )
        .unwrap();
        add_comment(&mut db, "b", "author", "past", 1).unwrap();
        link_tasks(&mut db, "a", "b", None, 2).unwrap();
        let cursor:i64=db.query_row("SELECT last_event_id FROM kanban_notify_subs WHERE task_id='b'
            AND platform='slack' AND chat_id='room' AND thread_id='thread' AND user_id='u' AND user_id_alt='alt'
            AND chat_type='dm' AND notifier_profile='profile' AND delivery_mode='notify+wake'
            AND delivery_metadata='data' AND created_at=2",[],|r|r.get(0)).unwrap();
        assert_eq!(cursor, list_events(&db, "b").unwrap().last().unwrap().id);
        link_tasks(&mut db, "a", "b", None, 3).unwrap();
        assert_eq!(
            cursor,
            db.query_row(
                "SELECT last_event_id FROM kanban_notify_subs WHERE task_id='b'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap()
        );
    }
    #[test]
    fn subscription_failure_rolls_back_link_and_events() {
        let mut db = board();
        db.execute_batch("DROP TABLE kanban_notify_subs").unwrap();
        assert!(link_tasks(&mut db, "a", "b", None, 1).is_err());
        assert!(parent_ids(&db, "b").unwrap().is_empty());
        assert!(list_events(&db, "b").unwrap().is_empty());
        assert_eq!(
            db.query_row("SELECT status FROM tasks WHERE id='b'", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "ready"
        );
    }
}

/// Optional, explicit post-commit observer. The host supplies the board scope.
/// The event carries field names only, never model or provider values.
pub type TaskUpdateObserver<'a> = dyn FnMut(&str, &Value) + 'a;
fn notify_assignment_update(
    db: &Connection,
    task_id: &str,
    fields: &[&str],
    observer: Option<&mut TaskUpdateObserver<'_>>,
) {
    let Some(observe) = observer else { return };
    let Ok((assignee, run)) = db.query_row(
        "SELECT assignee,current_run_id FROM tasks WHERE id=?",
        [task_id],
        |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<i64>>(1)?,
            ))
        },
    ) else {
        return;
    };
    let event = json!({"task_id":task_id,"assignee":assignee,"run_id":run,"changed_fields":fields});
    // An optional listener cannot invalidate a mutation already committed.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        observe("on_kanban_task_updated", &event)
    }));
}
pub fn assign_task(
    db: &mut Connection,
    task_id: &str,
    profile: Option<&str>,
    now: i64,
) -> std::result::Result<bool, String> {
    assign_task_with_observer(db, task_id, profile, now, None)
}
pub fn assign_task_with_observer(
    db: &mut Connection,
    task_id: &str,
    profile: Option<&str>,
    now: i64,
    observer: Option<&mut TaskUpdateObserver<'_>>,
) -> std::result::Result<bool, String> {
    let profile = profile.map(|p| p.trim().to_lowercase());
    if profile.as_deref() == Some("") {
        return Err("profile name cannot be empty".into());
    }
    let sql_err = |e: rusqlite::Error| e.to_string();
    super::kanban_db_connect::check_write(db).map_err(sql_err)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sql_err)?;
    let row = tx
        .query_row(
            "SELECT status,claim_lock IS NOT NULL,assignee FROM tasks WHERE id=?",
            [task_id],
            |r| {
                Ok((
                    text(r, "status")?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()
        .map_err(sql_err)?;
    let Some((status, claimed, old)) = row else {
        return Ok(false);
    };
    if status == "running" && claimed {
        return Err(format!("cannot reassign {task_id}: currently running (claimed). Wait for completion or reclaim the stale lock first."));
    }
    // An idempotent assignment must not clear the per-assignee failure breaker.
    let sql = if old != profile {
        "UPDATE tasks SET assignee=?,consecutive_failures=0,last_failure_error=NULL WHERE id=?"
    } else {
        "UPDATE tasks SET assignee=? WHERE id=?"
    };
    tx.execute(sql, params![profile, task_id])
        .map_err(sql_err)?;
    append_event(
        &tx,
        task_id,
        "assigned",
        Some(json!({"assignee":profile,"from":old})),
        None,
        now,
    )
    .map_err(sql_err)?;
    tx.commit().map_err(sql_err)?;
    notify_assignment_update(db, task_id, &["assignee"], observer);
    Ok(true)
}

/// Changing a running task's override affects its next dispatch only.
pub fn set_model_override(
    db: &mut Connection,
    task_id: &str,
    model: Option<&str>,
    provider: Option<&str>,
    now: i64,
) -> std::result::Result<bool, String> {
    set_model_override_with_observer(db, task_id, model, provider, now, None)
}
pub fn set_model_override_with_observer(
    db: &mut Connection,
    task_id: &str,
    model: Option<&str>,
    provider: Option<&str>,
    now: i64,
    observer: Option<&mut TaskUpdateObserver<'_>>,
) -> std::result::Result<bool, String> {
    let (model, provider) = normalize_model(model, provider)?;
    let sql_err = |e: rusqlite::Error| e.to_string();
    super::kanban_db_connect::check_write(db).map_err(sql_err)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sql_err)?;
    let status = tx
        .query_row("SELECT status FROM tasks WHERE id=?", [task_id], |r| {
            text(r, "status")
        })
        .optional()
        .map_err(sql_err)?;
    match status.as_deref() {
        None => return Ok(false),
        Some("archived") => {
            return Err(format!(
                "cannot set model override on archived task {task_id}"
            ))
        }
        _ => {}
    }
    tx.execute(
        "UPDATE tasks SET model_override=?,provider_override=? WHERE id=?",
        params![model, provider, task_id],
    )
    .map_err(sql_err)?;
    append_event(
        &tx,
        task_id,
        "model_override_set",
        Some(json!({"model":model,"provider":provider})),
        None,
        now,
    )
    .map_err(sql_err)?;
    tx.commit().map_err(sql_err)?;
    notify_assignment_update(
        db,
        task_id,
        &["model_override", "provider_override"],
        observer,
    );
    Ok(true)
}

#[cfg(test)]
mod assignment_tests {
    use super::*;
    fn board() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        super::super::kanban_db_connect::init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,assignee,claim_lock,current_run_id,consecutive_failures,last_failure_error,created_at) VALUES
            ('a','A','ready','dev',NULL,NULL,2,'failed',0),
            ('r','R','running','dev','lock',42,1,'failure',0),
            ('z','Z','archived','dev',NULL,NULL,0,NULL,0)").unwrap();
        db
    }
    #[test]
    fn assignment_keeps_same_profile_breaker_and_records_handoff() {
        let mut db = board();
        assert!(assign_task(&mut db, "a", Some(" DEV "), 1).unwrap());
        let state = |db: &Connection| {
            db.query_row(
                "SELECT assignee,consecutive_failures,last_failure_error FROM tasks WHERE id='a'",
                [],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        assert_eq!(state(&db), (Some("dev".into()), 2, Some("failed".into())));
        assert!(assign_task(&mut db, "a", Some("Closer"), 2).unwrap());
        assert_eq!(state(&db), (Some("closer".into()), 0, None));
        assert!(assign_task(&mut db, "a", None, 3).unwrap());
        let events = list_events(&db, "a").unwrap();
        assert_eq!(events[0].payload, json!({"assignee":"dev","from":"dev"}));
        assert_eq!(events[1].payload, json!({"assignee":"closer","from":"dev"}));
        assert_eq!(events[2].payload, json!({"assignee":null,"from":"closer"}));
        assert!(!assign_task(&mut db, "absent", None, 4).unwrap());
        assert!(assign_task(&mut db, "a", Some(" "), 5).is_err());
    }
    #[test]
    fn model_changes_do_not_steal_a_claim() {
        let mut db = board();
        assert!(assign_task(&mut db, "r", None, 1).is_err());
        assert!(set_model_override(&mut db, "z", Some("m"), None, 1).is_err());
        assert!(set_model_override(&mut db, "r", None, Some("anthropic"), 1).is_err());
        let mut notice = Value::Null;
        {
            let mut observer = |name: &str, v: &Value| notice = json!([name, v]);
            assert!(set_model_override_with_observer(
                &mut db,
                "r",
                Some(" m "),
                Some(" anthropic "),
                2,
                Some(&mut observer)
            )
            .unwrap());
        }
        assert_eq!(
            notice,
            json!(["on_kanban_task_updated",{"task_id":"r","assignee":"dev","run_id":42,"changed_fields":["model_override","provider_override"]}])
        );
        assert!(db.query_row("SELECT claim_lock='lock' AND current_run_id=42 AND status='running' AND model_override='m' AND provider_override='anthropic' FROM tasks WHERE id='r'",[],|r|r.get::<_,bool>(0)).unwrap());
        assert!(set_model_override(&mut db, "r", None, None, 3).unwrap());
        let events = list_events(&db, "r").unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].kind, "model_override_set");
        assert_eq!(events[1].payload, json!({"model":null,"provider":null}));
    }
    #[test]
    fn assignment_rollback_and_delegation() {
        let mut db = board();
        super::super::kanban_db_connect::delegated_scope(true, || {
            assert!(assign_task(&mut db, "a", None, 1).is_err());
            assert!(set_model_override(&mut db, "a", None, None, 1).is_err());
        });
        db.execute_batch("DROP TABLE task_events").unwrap();
        assert!(assign_task(&mut db, "a", None, 2).is_err());
        assert!(set_model_override(&mut db, "a", Some("m"), None, 2).is_err());
        assert!(db.query_row("SELECT assignee='dev' AND consecutive_failures=2 AND model_override IS NULL FROM tasks WHERE id='a'",[],|r|r.get::<_,bool>(0)).unwrap());
    }
}

#[cfg(test)]
mod task_creation_tests {
    use super::super::kanban_db_connect::{delegated_scope, init_db};
    use super::*;

    #[test]
    fn dependencies_and_creation_are_atomic() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        let p = create_task(
            &mut db,
            &json!({"title":"parent","tenant":"east","session_id":"s"}),
            1,
        )
        .unwrap();
        db.execute("INSERT INTO kanban_notify_subs(task_id,platform,chat_id,created_at,chat_type) VALUES(?,'slack','c',1,'group')", [&p]).unwrap();
        let new = json!({"title":" child ","parents":[p,p],"creator_task_id":p,"skills":["alpha"," alpha "],
            "assignee":"Alice","idempotency_key":"a"});
        let id = create_task(&mut db, &new, 2).unwrap();
        assert_eq!(create_task(&mut db, &new, 3).unwrap(), id);
        assert_eq!(parent_ids(&db, &id).unwrap(), vec![p]);
        assert!(db
            .query_row(
                "SELECT status='todo' AND tenant='east' AND session_id='s' AND title='child'
            AND assignee='alice' AND skills='[\"alpha\"]' FROM tasks WHERE id=?",
                [&id],
                |r| r.get::<_, bool>(0)
            )
            .unwrap());
        assert!(db.query_row("SELECT chat_type='group' AND last_event_id=(SELECT max(id) FROM task_events WHERE task_id=?1)
            FROM kanban_notify_subs WHERE task_id=?1", [&id], |r|r.get::<_,bool>(0)).unwrap());
        let before = list_events(&db, &id).unwrap();
        assert_eq!(before.len(), 2);
        assert_eq!(before[1].kind, "dependency_wait");
        db.execute_batch("CREATE TRIGGER stop_event BEFORE INSERT ON task_events BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
        assert!(create_task(&mut db, &json!({"title":"bad"}), 4).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM tasks", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }

    #[test]
    fn creation_rejects_invalid_and_delegated_requests() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        for bad in [
            json!({"title":" "}),
            json!({"title":"t","skills":["web"]}),
            json!({"title":"t","parents":["missing"]}),
            json!({"title":"t","provider_override":"p"}),
            json!({"title":"t","completion_contract":"invalid"}),
        ] {
            assert!(create_task(&mut db, &bad, 1).is_err());
        }
        let input = json!({"title":"t","initial_status":"blocked","workspace_kind":"dir",
            "board_meta":{"default_workdir":"/repo"}});
        assert!(delegated_scope(true, || create_task(&mut db, &input, 1)).is_err());
        let id = create_task(&mut db, &input, 2).unwrap();
        assert_eq!(list_events(&db, &id).unwrap()[1].kind, "blocked");
        assert_eq!(
            db.query_row("SELECT workspace_path FROM tasks WHERE id=?", [&id], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "/repo"
        );
    }
}

pub type GoalCheck<'a> = dyn Fn(&Value, &str) -> std::result::Result<(), String> + 'a;

/// Optional services are provided by the caller. The CLI never starts a judge or a GitHub client.
#[derive(Default)]
pub struct Completion<'a> {
    pub result: Option<&'a str>,
    pub summary: Option<&'a str>,
    pub metadata: Option<&'a Value>,
    pub created_cards: &'a [String],
    pub expected_run_id: Option<i64>,
    pub force: bool,
    pub caller_cwd: Option<&'a std::path::Path>,
    pub github: Option<&'a mut dyn super::kanban_pr_acceptance::GitHub>,
    pub goal_check: Option<&'a GoalCheck<'a>>,
    pub worker_alive: Option<&'a dyn Fn(i64, Option<i64>) -> bool>,
}

fn completion_line(text: Option<&str>, cap: usize) -> Option<String> {
    text?
        .trim()
        .lines()
        .next()
        .map(|s| s.chars().take(cap).collect())
}

fn completion_refs(
    db: &Connection,
    result: Option<&str>,
    summary: Option<&str>,
) -> Result<Vec<String>> {
    let mut refs = Vec::new();
    let mut exists = db.prepare("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?)")?;
    for prose in [summary, result].into_iter().flatten() {
        for word in prose.split(|c: char| !c.is_alphanumeric() && c != '_') {
            if let Some(hex) = word.strip_prefix("t_") {
                if hex.len() >= 8
                    && hex
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                    && !refs.iter().any(|s| s == word)
                    && !exists.query_row([word], |r| r.get::<_, bool>(0))?
                {
                    refs.push(word.to_owned());
                }
            }
        }
    }
    Ok(refs)
}

fn completion_parents(db: &Connection, id: &str) -> Result<Vec<String>> {
    let mut stmt = db.prepare(
        "SELECT p.id,p.status FROM task_links l JOIN tasks p ON p.id=l.parent_id
        WHERE l.child_id=? AND p.status NOT IN ('done','archived') ORDER BY p.id",
    )?;
    let items = stmt.query_map([id], |row| {
        Ok(format!("{} ({})", text(row, "id")?, text(row, "status")?))
    })?;
    items.collect()
}

fn completion_cards(
    db: &Connection,
    id: &str,
    claimed: &[String],
) -> Result<(Vec<String>, Vec<String>)> {
    let mut verified = Vec::new();
    let mut phantom = Vec::new();
    let mut stmt = db.prepare(
        "SELECT EXISTS(SELECT 1 FROM tasks t JOIN tasks owner ON owner.id=?1
        WHERE t.id=?2 AND t.created_by IS NOT NULL AND (t.created_by=?1
        OR (owner.assignee!='' AND t.created_by=owner.assignee)
        OR EXISTS(SELECT 1 FROM task_links WHERE parent_id=?1 AND child_id=?2)))",
    )?;
    let mut seen = std::collections::BTreeSet::new();
    for card in claimed.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if seen.insert(card) {
            if stmt.query_row([id, card], |r| r.get::<_, bool>(0))? {
                verified.push(card.to_owned());
            } else {
                phantom.push(card.to_owned());
            }
        }
    }
    Ok((verified, phantom))
}

fn completion_close_run(
    tx: &Connection,
    task: &Value,
    handoff: Option<&str>,
    metadata: &Value,
    now: i64,
) -> Result<Option<i64>> {
    let id = task["id"].as_str().unwrap_or_default();
    let data = metadata
        .as_object()
        .filter(|o| !o.is_empty())
        .map(|_| metadata.to_string());
    if let Some(run) = task["current_run_id"].as_i64() {
        let changed = tx.execute(
            "UPDATE task_runs SET status='done',outcome='completed',summary=?,error=NULL,
            metadata=?,ended_at=?,claim_expires=NULL WHERE task_id=? AND id=? AND ended_at IS NULL",
            params![handoff, data, now, id, run],
        )?;
        if changed != 1 {
            return Err(rusqlite::Error::InvalidParameterName(
                "stale task run".into(),
            ));
        }
        return Ok(Some(run));
    }
    let manual =
        task["status"] == "review" && handoff.unwrap_or_default().is_empty() && data.is_none();
    if !manual && handoff.unwrap_or_default().is_empty() && data.is_none() {
        return Ok(None);
    }
    let summary = if manual {
        Some(REVIEW_APPROVAL)
    } else {
        handoff
    };
    let data = if manual {
        Some(json!({"source_status":"review","approval":"manual"}).to_string())
    } else {
        data
    };
    tx.execute("INSERT INTO task_runs(task_id,profile,step_key,status,outcome,summary,metadata,started_at,ended_at)
        SELECT id,assignee,current_step_key,'completed','completed',?1,?2,?3,?3 FROM tasks WHERE id=?4",
        params![summary,data,now,id])?;
    Ok(Some(tx.last_insert_rowid()))
}

const REVIEW_APPROVAL: &str = "Review approved without additional evidence.";

pub fn complete_task(
    db: &mut Connection,
    id: &str,
    options: Completion<'_>,
    now: i64,
) -> std::result::Result<bool, String> {
    use super::kanban_db_context::rows;
    use super::kanban_pr_acceptance_store::{prepare_acceptance, record_acceptance, Acceptance};
    let sql = |e: rusqlite::Error| e.to_string();
    super::kanban_db_connect::check_write(db).map_err(sql)?;
    let read =
        |conn: &Connection| rows(conn, "SELECT * FROM tasks WHERE id=?", [id]).map(|mut v| v.pop());
    let Some(task) = read(db).map_err(sql)? else {
        return Ok(false);
    };
    let status = task["status"].as_str().unwrap_or_default();
    if !matches!(status, "ready" | "blocked" | "running" | "review")
        || options
            .expected_run_id
            .is_some_and(|r| task["current_run_id"].as_i64() != Some(r))
    {
        return Ok(false);
    }
    let blockers = completion_parents(db, id).map_err(sql)?;
    if !blockers.is_empty() {
        return Err(format!(
            "unsatisfied parent dependencies: {}",
            blockers.join(", ")
        ));
    }
    let handoff = options.summary.or(options.result);
    if task["goal_mode"] == 1 {
        let judge = options.goal_check.ok_or("goal approval required")?;
        judge(&task, handoff.unwrap_or_default().trim())?;
    }
    if status == "running"
        && !task["claim_lock"].is_null()
        && options.expected_run_id.is_none()
        && !options.force
    {
        if let Some(pid) = task["worker_pid"].as_i64().filter(|pid| *pid > 0) {
            if options
                .worker_alive
                .is_none_or(|alive| alive(pid, task["worker_started_at"].as_i64()))
            {
                return Err("worker owns this task; wait, reclaim, or use --force".into());
            }
        }
    }
    let (verified, phantom) = completion_cards(db, id, options.created_cards).map_err(sql)?;
    let reject = if !phantom.is_empty() {
        Some((
            "completion_blocked_hallucination",
            json!({"phantom_cards":phantom,"verified_cards":verified,
            "summary_preview":completion_line(handoff,200)}),
            "unverified created cards",
        ))
    } else if status != "review"
        && [options.result, options.summary, task["result"].as_str()]
            .into_iter()
            .flatten()
            .all(|s| s.trim().is_empty())
    {
        Some((
            "completion_blocked_empty_result",
            json!({"result_preview":completion_line(options.result,200),
            "summary_preview":completion_line(options.summary,200)}),
            "provide --result or --summary",
        ))
    } else {
        None
    };
    if let Some((kind, payload, message)) = reject {
        write_txn(db, false, |tx| {
            append_event(tx, id, kind, Some(payload), None, now)
        })
        .map_err(sql)?;
        return Err(message.into());
    }
    let raw = options.metadata.cloned().unwrap_or(Value::Null);
    if !raw.is_null() && !raw.is_object() {
        return Err("metadata must be an object".into());
    }
    if raw.get("_staged_artifacts").is_some() {
        return Err("internal attachment field".into());
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let metadata = super::kanban_db_workspace::anchor_relative_artifacts(
        db,
        id,
        &raw,
        options.caller_cwd,
        &home,
    )?;
    if task["workspace_kind"] == "scratch"
        && metadata["artifacts"].as_array().is_some_and(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .any(|s| !s.is_empty() && !s.contains("://"))
        })
    {
        return Err("scratch artifacts require attachment preservation before completion".into());
    }
    let acceptance = match task["completion_contract"].as_str().unwrap_or_default() {
        "" | "local-only" => Acceptance::LocalOnly,
        _ => prepare_acceptance(
            db,
            id,
            options.expected_run_id,
            &metadata,
            options
                .github
                .ok_or("explicit GitHub acceptance required")?,
        )
        .map_err(sql)?,
    };
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(sql)?;
    let Some(mut current) = read(&tx).map_err(sql)? else {
        return Ok(false);
    };
    if matches!(&acceptance, Acceptance::Prepared(_)) {
        current["completion_contract"] = task["completion_contract"].clone();
    }
    if current != task
        || !completion_parents(&tx, id).map_err(sql)?.is_empty()
        || completion_cards(&tx, id, options.created_cards)
            .map_err(sql)?
            .0
            != verified
    {
        return Ok(false);
    }
    match acceptance {
        Acceptance::Refused => return Ok(false),
        Acceptance::Prepared(p) => {
            if !record_acceptance(&tx, id, p).map_err(sql)? {
                tx.commit().map_err(sql)?;
                return Ok(false);
            }
        }
        Acceptance::LocalOnly => {}
    }
    tx.execute("UPDATE tasks SET status='done',result=?,completed_at=?,claim_lock=NULL,claim_expires=NULL,
        worker_pid=NULL,block_kind=NULL,block_recurrences=0,current_run_id=NULL,consecutive_failures=0,last_failure_error=NULL
        WHERE id=?",params![options.result,now,id]).map_err(sql)?;
    let run = completion_close_run(&tx, &task, handoff, &metadata, now).map_err(sql)?;
    let preview = completion_line(handoff, 400)
        .or_else(|| (status == "review").then(|| REVIEW_APPROVAL.to_owned()));
    let mut payload = super::kanban_db_workspace::artifact_event_fields(&metadata, &home);
    payload["result_len"] = json!(options.result.unwrap_or_default().chars().count());
    payload["summary"] = json!(preview);
    if !verified.is_empty() {
        payload["verified_cards"] = json!(verified);
    }
    append_event(&tx, id, "completed", Some(payload), run, now).map_err(sql)?;
    tx.commit().map_err(sql)?;
    if let Ok(refs) = completion_refs(db, options.result, options.summary) {
        if !refs.is_empty() {
            let _ = write_txn(db, false, |tx| {
                append_event(
                    tx,
                    id,
                    "suspected_hallucinated_references",
                    Some(json!({"phantom_refs":refs,"source":"completion_summary"})),
                    run,
                    now,
                )
            });
        }
    }
    recompute_ready(db, now, None)
        .map_err(|e| format!("completed {id}, dependency refresh failed: {e}"))?;
    Ok(true)
}

#[cfg(test)]
mod completion_tests {
    use super::*;
    fn board() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        super::super::kanban_db_connect::init_db(&mut db).unwrap();
        db.execute_batch(
            "INSERT INTO tasks(id,title,status,created_at) VALUES
            ('p','parent','ready',0),('c','child','todo',0),('r','review','review',0);
            INSERT INTO task_links VALUES('p','c');",
        )
        .unwrap();
        db
    }
    #[test]
    fn evidence_audit_and_dependency_wakeup() {
        let mut db = board();
        assert!(complete_task(&mut db, "p", Completion::default(), 1).is_err());
        assert_eq!(
            list_events(&db, "p").unwrap()[0].kind,
            "completion_blocked_empty_result"
        );
        let cards = vec![String::from("phantom")];
        assert!(complete_task(
            &mut db,
            "p",
            Completion {
                result: Some("ok"),
                created_cards: &cards,
                ..Default::default()
            },
            2
        )
        .is_err());
        assert_eq!(
            list_events(&db, "p").unwrap()[1].kind,
            "completion_blocked_hallucination"
        );
        assert!(complete_task(
            &mut db,
            "p",
            Completion {
                result: Some("完了\nt_deadbeef"),
                ..Default::default()
            },
            3
        )
        .unwrap());
        let events = list_events(&db, "p").unwrap();
        assert_eq!(events[2].payload["summary"], "完了");
        assert_eq!(events[3].payload["phantom_refs"], json!(["t_deadbeef"]));
        assert_eq!(
            db.query_row("SELECT status FROM tasks WHERE id='c'", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "ready"
        );
        assert!(complete_task(&mut db, "r", Completion::default(), 4).unwrap());
        assert_eq!(
            db.query_row("SELECT summary FROM task_runs WHERE task_id='r'", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            REVIEW_APPROVAL
        );
    }
    #[test]
    fn stale_or_missing_run_proof_cannot_close_a_claim() {
        let mut db = board();
        db.execute_batch("INSERT INTO task_runs(id,task_id,status,started_at,worker_pid) VALUES(1,'p','running',0,42);
            UPDATE tasks SET status='running',current_run_id=1,worker_pid=42,claim_lock='lock' WHERE id='p';").unwrap();
        let request = |run| Completion {
            result: Some("finished"),
            expected_run_id: run,
            ..Default::default()
        };
        assert!(complete_task(&mut db, "p", request(None), 1).is_err());
        assert!(!complete_task(&mut db, "p", request(Some(2)), 2).unwrap());
        assert!(complete_task(&mut db, "p", request(Some(1)), 3).unwrap());
        assert!(db.query_row("SELECT ended_at=3 AND outcome='completed' AND worker_pid=42 FROM task_runs WHERE id=1",[],|r|r.get::<_,bool>(0)).unwrap());
    }
    #[test]
    fn goal_and_contract_do_not_trigger_external_work() {
        let mut db = board();
        db.execute_batch("UPDATE tasks SET goal_mode=1 WHERE id='p'; UPDATE tasks SET completion_contract='org/repo' WHERE id='r'").unwrap();
        for id in ["p", "r"] {
            assert!(complete_task(
                &mut db,
                id,
                Completion {
                    result: Some("done"),
                    force: true,
                    ..Default::default()
                },
                1
            )
            .is_err());
            assert!(list_events(&db, id).unwrap().is_empty());
        }
    }
}

pub const BLOCK_RECURRENCE_LIMIT: i64 = 2;

fn park_parents_satisfied(db: &Connection, id: &str) -> Result<bool> {
    db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM task_links l JOIN tasks p ON p.id=l.parent_id
        WHERE l.child_id=? AND p.status NOT IN ('done','archived'))",
        [id],
        |r| r.get(0),
    )
}

fn park_finish_run(
    db: &Connection,
    id: &str,
    run: Option<i64>,
    reason: Option<&str>,
    now: i64,
) -> Result<Option<i64>> {
    if let Some(rid) = run {
        // Keep the closed run's PID, start stamp and claim token for later worker cleanup.
        db.execute("UPDATE task_runs SET status='blocked',outcome='blocked',summary=?,error=NULL,
            metadata=NULL,ended_at=?,claim_expires=NULL WHERE id=? AND task_id=? AND ended_at IS NULL",
            params![reason,now,rid,id])?;
        db.execute("UPDATE tasks SET current_run_id=NULL WHERE id=?", [id])?;
    } else if reason.is_some_and(|s| !s.is_empty()) {
        db.execute("INSERT INTO task_runs(task_id,profile,step_key,status,outcome,summary,started_at,ended_at)
            SELECT id,assignee,current_step_key,'blocked','blocked',?,?,? FROM tasks WHERE id=?",
            params![reason,now,now,id])?;
        return Ok(Some(db.last_insert_rowid()));
    }
    Ok(run)
}

pub fn block_task(
    db: &mut Connection,
    id: &str,
    reason: Option<&str>,
    kind: Option<&str>,
    expected_run_id: Option<i64>,
    now: i64,
) -> Result<bool> {
    block_task_with_observer(db, id, reason, kind, expected_run_id, now, |_, _, _| {})
}

/// Observe the committed block. Classifying a previously parked card is audit-only.
pub fn block_task_with_observer(
    db: &mut Connection,
    id: &str,
    reason: Option<&str>,
    kind: Option<&str>,
    expected_run_id: Option<i64>,
    now: i64,
    observe: impl FnOnce(&str, Option<i64>, Option<&str>),
) -> Result<bool> {
    if kind.is_some_and(|v| !super::kanban_constants::VALID_BLOCK_KINDS.contains(&v)) {
        return Err(rusqlite::Error::InvalidParameterName(
            "invalid block kind".into(),
        ));
    }
    let (changed, notify) = write_txn(db, false, |tx| {
        let row=tx.query_row("SELECT status,block_kind,coalesce(block_recurrences,0),current_run_id FROM tasks WHERE id=?",[id],
            |r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,i64>(2)?,r.get::<_,Option<i64>>(3)?))).optional()?;
        let Some((status, previous, count, run)) = row else {
            return Ok((false, None));
        };
        if status == "blocked" {
            if kind.is_none() || expected_run_id.is_some() || previous.is_some() || run.is_some() {
                return Ok((false, None));
            }
            if tx.execute(
                "UPDATE tasks SET block_kind=?,block_recurrences=1
                WHERE id=? AND status='blocked' AND block_kind IS NULL AND current_run_id IS NULL",
                params![kind, id],
            )? != 1
            {
                return Ok((false, None));
            }
            append_event(
                tx,
                id,
                "blocked",
                Some(json!({"kind":kind,"reason":reason,"classified_in_place":true})),
                None,
                now,
            )?;
            return Ok((true, None));
        }
        if !matches!(status.as_str(), "running" | "ready")
            || expected_run_id.is_some() && run != expected_run_id
        {
            return Ok((false, None));
        }
        let source = if status == "running"
            && run.is_some()
            && latest(
                tx,
                id,
                "SELECT payload FROM task_events WHERE task_id=?1 AND kind='claimed'
             AND run_id=(SELECT current_run_id FROM tasks WHERE id=?1) ORDER BY id DESC LIMIT 1",
            )?["source_status"]
                == "review"
        {
            "review"
        } else {
            "ready"
        };
        let rekind = kind == Some("dependency") && park_parents_satisfied(tx, id)?;
        let kind = if rekind { Some("needs_input") } else { kind };
        let mut payload = json!({"reason":reason,"kind":kind,"source_status":source});
        if rekind {
            payload["requested_kind"] = json!("dependency");
            payload["rekind_reason"] = json!("no_open_parent");
        }
        let (to, event, recurrences) = if kind == Some("dependency") {
            ("todo", "dependency_wait", count)
        } else {
            let n = if previous.as_deref() == kind {
                count.saturating_add(1)
            } else {
                1
            };
            payload["recurrences"] = json!(n);
            if n >= BLOCK_RECURRENCE_LIMIT {
                payload["limit"] = json!(BLOCK_RECURRENCE_LIMIT);
                ("triage", "block_loop_detected", n)
            } else {
                ("blocked", "blocked", n)
            }
        };
        if tx.execute("UPDATE tasks SET status=?1,claim_lock=NULL,claim_expires=NULL,worker_pid=NULL,block_kind=?2,
            block_recurrences=?3 WHERE id=?4 AND status IN ('running','ready') AND (?5 IS NULL OR current_run_id=?5)",
            params![to,kind,recurrences,id,expected_run_id])?!=1{return Ok((false,None))}
        let ended = park_finish_run(tx, id, run, reason, now)?;
        append_event(tx, id, event, Some(payload), ended, now)?;
        Ok((true, Some(ended)))
    })?;
    if let Some(ended) = notify {
        observe(id, ended, reason);
    }
    Ok(changed)
}

pub fn unblock_task(db: &mut Connection, id: &str, now: i64) -> Result<bool> {
    write_txn(db, false, |tx| {
        let Some((status,run))=tx.query_row("SELECT status,current_run_id FROM tasks WHERE id=? AND status IN ('blocked','scheduled')",
            [id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<i64>>(1)?))).optional()? else{return Ok(false)};
        let resume = if status == "blocked" {
            resume_status(tx, id)?
        } else {
            "ready"
        };
        if let Some(rid) = run {
            tx.execute("UPDATE task_runs SET status='reclaimed',outcome='reclaimed',summary=coalesce(summary,'invariant recovery on unblock'),
                ended_at=?,claim_lock=NULL,claim_expires=NULL,worker_pid=NULL WHERE id=? AND task_id=? AND ended_at IS NULL",params![now,rid,id])?;
        }
        let target = if park_parents_satisfied(tx, id)? {
            resume
        } else {
            "todo"
        };
        // Manual unblock resets the retry budget, preserving the recurrence counter.
        if tx.execute("UPDATE tasks SET status=?,current_run_id=NULL,scheduled_until=NULL,consecutive_failures=0,
            last_failure_error=NULL WHERE id=? AND status IN ('blocked','scheduled')",params![target,id])?!=1{return Ok(false)}
        let payload = (target != "ready" || resume != "ready")
            .then(|| json!({"status":target,"resume_status":resume}));
        append_event(tx, id, "unblocked", payload, None, now)?;
        Ok(true)
    })
}

#[cfg(test)]
mod park_db_tests {
    use super::*;
    fn park_board() -> Result<Connection> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(SCHEMA_SQL)?;
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at) VALUES('t','T','ready',1),('p','P','ready',2)")?;
        Ok(db)
    }
    #[test]
    fn typed_block_survives_manual_unblock() -> Result<()> {
        let mut db = park_board()?;
        assert!(block_task(
            &mut db,
            "t",
            Some("why"),
            Some("dependency"),
            None,
            3
        )?);
        let events = list_events(&db, "t")?;
        assert_eq!(events[0].payload["kind"], "needs_input");
        assert!(events[0].run_id.is_some());
        assert!(!block_task(&mut db, "t", None, Some("transient"), None, 4)?);
        assert!(unblock_task(&mut db, "t", 5)?);
        assert!(block_task(
            &mut db,
            "t",
            None,
            Some("needs_input"),
            None,
            6
        )?);
        assert_eq!(list_events(&db, "t")?[2].kind, "block_loop_detected");
        assert!(!unblock_task(&mut db, "t", 7)?);
        Ok(())
    }
    #[test]
    fn worker_fence_review_and_dependency() -> Result<()> {
        let mut db = park_board()?;
        db.execute_batch("UPDATE tasks SET status='running',current_run_id=8 WHERE id='t';
            INSERT INTO task_runs(id,task_id,status,started_at,worker_pid) VALUES(8,'t','running',1,42)")?;
        append_event(
            &db,
            "t",
            "claimed",
            Some(json!({"source_status":"review"})),
            Some(8),
            2,
        )?;
        assert!(!block_task(&mut db, "t", None, None, Some(7), 3)?);
        assert!(block_task(&mut db, "t", None, None, Some(8), 4)?);
        assert_eq!(
            db.query_row(
                "SELECT worker_pid FROM task_runs WHERE id=8 AND ended_at=4",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            42
        );
        assert!(unblock_task(&mut db, "t", 5)?);
        assert_eq!(list_events(&db, "t")?[2].payload["status"], "review");
        db.execute_batch("INSERT INTO task_links VALUES('t','p')")?;
        assert!(block_task(&mut db, "p", None, Some("dependency"), None, 6)?);
        assert_eq!(list_events(&db, "p")?[0].kind, "dependency_wait");
        Ok(())
    }
    #[test]
    fn classify_failure_in_place_and_reclaim_leak() -> Result<()> {
        let mut db = park_board()?;
        db.execute_batch(
            "UPDATE tasks SET status='blocked',last_failure_error='failure' WHERE id='t'",
        )?;
        assert!(!block_task(
            &mut db,
            "t",
            None,
            Some("capability"),
            Some(1),
            3
        )?);
        assert!(block_task(&mut db, "t", None, Some("capability"), None, 4)?);
        assert_eq!(
            db.query_row(
                "SELECT last_failure_error FROM tasks WHERE id='t'",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "failure"
        );
        db.execute_batch(
            "UPDATE tasks SET current_run_id=4 WHERE id='t';
            INSERT INTO task_runs(id,task_id,status,started_at) VALUES(4,'t','running',2);
            INSERT INTO task_links VALUES('p','t')",
        )?;
        assert!(unblock_task(&mut db, "t", 5)?);
        assert_eq!(list_events(&db, "t")?[1].payload["status"], "todo");
        assert_eq!(
            db.query_row("SELECT outcome FROM task_runs WHERE id=4", [], |r| r
                .get::<_, String>(0))?,
            "reclaimed"
        );
        Ok(())
    }
}

/// Host verification uses existing evidence only. No implicit inference,
/// worker launch, credential forwarding or filesystem writes.
pub trait ReviewGuard {
    fn goal_accepted(&self, _db: &Connection, _id: &str, _summary: &str) -> bool {
        false
    }
    fn worker_alive(&self, _pid: i64, _started: Option<i64>) -> Option<bool> {
        None
    }
    /// Verify that all referenced files are already durably preserved.
    /// Return the trusted handoff's artifact fields, or refuse the handoff.
    fn durable_artifacts(
        &self,
        _db: &Connection,
        _id: &str,
        _summary: &str,
        _metadata: &Value,
    ) -> Option<Value> {
        None
    }
}
pub struct ReviewLocal;
impl ReviewGuard for ReviewLocal {}
fn review_error(e: rusqlite::Error) -> String {
    e.to_string()
}
fn review_nonblank(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}
fn review_sensitive(s: &str) -> bool {
    let folded = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    [
        "password",
        "passwd",
        "apikey",
        "token",
        "secret",
        "bearer",
        "authorization",
        "cookie",
        "privatekey",
        "credential",
        "accesskey",
        "signature",
        "passphrase",
        "ghp",
        "githubpat",
        "xoxb",
        "skant",
        "skproj",
        "akia",
    ]
    .iter()
    .any(|hint| folded.contains(*hint))
}
/// Conservative local masking for review text, including nested metadata.
/// A matched value is withheld in full so multi-line credentials cannot leak.
pub fn review_redact(text: &str) -> String {
    if review_sensitive(text)
        || text.contains("://")
        || text.contains("-----BEGIN")
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        || text.split_whitespace().any(|word| {
            word.starts_with("sk-")
                || word.starts_with("gho_")
                || (word.len() >= 24
                    && word.is_ascii()
                    && word.bytes().any(|b| b.is_ascii_digit())
                    && word.bytes().any(|b| b.is_ascii_alphabetic()))
        })
    {
        "[REDACTED]".into()
    } else {
        text.to_owned()
    }
}
fn review_redact_value(v: &mut Value) {
    match v {
        Value::String(s) => *s = review_redact(s),
        Value::Array(a) => a.iter_mut().for_each(review_redact_value),
        Value::Object(o) => {
            for (key, item) in o.iter_mut() {
                if review_sensitive(key) {
                    *item = json!("[REDACTED]");
                } else {
                    review_redact_value(item);
                }
            }
        }
        _ => {}
    }
}
fn review_latest(db: &Connection, id: &str, kind: &str, run: Option<i64>) -> Result<Option<Value>> {
    db.query_row("SELECT payload FROM task_events WHERE task_id=?1 AND kind=?2 AND (?3 IS NULL OR run_id=?3) ORDER BY id DESC LIMIT 1",
        params![id,kind,run],|r|Ok(serde_json::from_str(&text(r,"payload")?).unwrap_or_default())).optional()
}
fn review_landing(db: &Connection, id: &str) -> Result<&'static str> {
    let blocked: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_links l JOIN tasks t ON l.parent_id=t.id
        WHERE l.child_id=? AND t.status NOT IN ('done','archived'))",
        [id],
        |r| r.get(0),
    )?;
    Ok(if blocked { "todo" } else { "ready" })
}
fn review_prior_reviewer(db: &Connection, id: &str) -> std::result::Result<Option<String>, String> {
    let run=db.query_row("SELECT id FROM task_runs WHERE task_id=? AND outcome='changes_requested' ORDER BY id DESC LIMIT 1",
        [id],|r|r.get::<_,i64>(0)).optional().map_err(review_error)?;
    let Some(run) = run else { return Ok(None) };
    let event = review_latest(db, id, "changes_requested", Some(run))
        .map_err(review_error)?
        .unwrap_or_default();
    let name=review_nonblank(&event["reviewer"]).ok_or("re-review has no durable reviewer provenance (the latest changes_requested event is missing or malformed); pass reviewer= explicitly")?;
    Ok(Some(name.trim().to_lowercase()))
}
fn review_finish(
    db: &Connection,
    id: &str,
    run: i64,
    (status, outcome): (&str, &str),
    summary: Option<&str>,
    metadata: Option<&str>,
    now: i64,
) -> std::result::Result<(), String> {
    if db.execute("UPDATE task_runs SET status=?,outcome=?,summary=?,error=NULL,metadata=?,ended_at=?,claim_expires=NULL
        WHERE id=? AND task_id=? AND ended_at IS NULL",params![status,outcome,summary,metadata,now,run,id]).map_err(review_error)?!=1{
        return Err("review run missing, closed or owned by another task".into());
    }
    Ok(())
}
#[derive(Default)]
pub struct ReviewRequest<'a> {
    pub summary: Option<&'a str>,
    pub metadata: Option<Value>,
    pub reviewer: Option<&'a str>,
    pub expected_run_id: Option<i64>,
    pub force: bool,
}
pub fn review_request(
    db: &mut Connection,
    id: &str,
    request: ReviewRequest<'_>,
    now: i64,
    guard: &dyn ReviewGuard,
) -> std::result::Result<Option<String>, String> {
    super::kanban_db_connect::check_write(db).map_err(review_error)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(review_error)?;
    if review_landing(&tx, id).map_err(review_error)? != "ready" {
        return Err("parent dependencies are not satisfied".into());
    }
    let (assignee,status,claimed,run,pid,started,goal,workspace)=tx.query_row(
        "SELECT assignee,status,claim_lock IS NOT NULL,current_run_id,worker_pid,worker_started_at,goal_mode,workspace_path
        FROM tasks WHERE id=?",[id],|r|Ok((r.get::<_,Option<String>>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?,
        r.get::<_,Option<i64>>(3)?,r.get::<_,Option<i64>>(4)?,r.get::<_,Option<i64>>(5)?,r.get::<_,bool>(6)?,r.get::<_,Option<String>>(7)?)))
        .optional().map_err(review_error)?.ok_or("task not found")?;
    if !matches!(status.as_str(), "running" | "ready")
        || request.expected_run_id.is_some() && request.expected_run_id != run
    {
        return Err(
            "task is not in running/ready (or expected_run_id did not match the current run)"
                .into(),
        );
    }
    if status == "running"
        && claimed
        && request.expected_run_id.is_none()
        && !request.force
        && pid.is_some_and(|p| p != 0 && guard.worker_alive(p, started) != Some(false))
    {
        return Err("task is running under a live claim; pass expected_run_id or force=True instead of clearing the live run's claim".into());
    }
    let raw = request.summary.unwrap_or_default();
    let summary = request.summary.map(review_redact);
    if goal && !guard.goal_accepted(&tx, id, summary.as_deref().unwrap_or_default()) {
        return Err("goal review handoff requires verified acceptance evidence".into());
    }
    let reviewer = match request.reviewer {
        Some(s) if s.trim().is_empty() => return Err("profile name cannot be empty".into()),
        Some(s) => Some(s.trim().to_lowercase()),
        None => review_prior_reviewer(&tx, id)?,
    };
    let mut implementer = None;
    if let Some(run_id) = run {
        implementer = tx
            .query_row(
                "SELECT profile FROM task_runs WHERE id=? AND task_id=?",
                params![run_id, id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(review_error)?
            .flatten();
    }
    if implementer.is_none() && assignee != reviewer {
        implementer = assignee;
    }
    let mut metadata = request.metadata.unwrap_or_default();
    if !metadata.is_null() && !metadata.is_object() {
        return Err("metadata must be a JSON object".into());
    }
    if metadata.get("_staged_artifacts").is_some() {
        return Err("reserved artifact metadata".into());
    }
    review_redact_value(&mut metadata);
    let mut payload = json!({"implementer":implementer,"reviewer":reviewer,"summary":summary.as_deref().and_then(|s|s.trim().lines().next()).map(|s|s.chars().take(400).collect::<String>())});
    let prose = workspace
        .as_deref()
        .filter(|p| !p.is_empty())
        .is_some_and(|p| raw.contains(&format!("{p}/")) || raw.contains(&format!("{p}\\")));
    if prose || (!metadata["artifacts"].is_null() && metadata["artifacts"] != json!([])) {
        let durable = guard
            .durable_artifacts(&tx, id, raw, &metadata)
            .ok_or("review artifacts must be preserved before handoff")?;
        let files = durable["artifacts"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("missing durable artifacts")?;
        if files.iter().any(|v| review_nonblank(v).is_none()) {
            return Err("invalid durable artifact".into());
        }
        metadata["artifacts"] = json!(files);
        payload["artifacts"] = json!(files);
    }
    let encoded = metadata
        .as_object()
        .filter(|o| !o.is_empty())
        .map(|_| metadata.to_string());
    if tx.execute("UPDATE tasks SET status='review',claim_lock=NULL,claim_expires=NULL,worker_pid=NULL,
        current_run_id=NULL,assignee=coalesce(?,assignee) WHERE id=? AND status IN ('running','ready') AND current_run_id IS ?",
        params![reviewer,id,run]).map_err(review_error)?!=1{return Err("task changed during review handoff".into());}
    let event_run = if let Some(n) = run {
        review_finish(
            &tx,
            id,
            n,
            ("review", "review_requested"),
            summary.as_deref(),
            encoded.as_deref(),
            now,
        )?;
        Some(n)
    } else if summary.as_deref().is_some_and(|s| !s.is_empty()) || encoded.is_some() {
        tx.execute("INSERT INTO task_runs(task_id,profile,step_key,status,outcome,summary,metadata,started_at,ended_at)
            SELECT id,?,current_step_key,'review_requested','review_requested',?,?,?,? FROM tasks WHERE id=?",
            params![implementer,summary,encoded,now,now,id]).map_err(review_error)?;
        Some(tx.last_insert_rowid())
    } else {
        None
    };
    append_event(&tx, id, "review_requested", Some(payload), event_run, now)
        .map_err(review_error)?;
    tx.commit().map_err(review_error)?;
    Ok(summary)
}

pub fn review_request_changes(
    db: &mut Connection,
    id: &str,
    reason: &str,
    expected: Option<i64>,
    now: i64,
) -> std::result::Result<String, String> {
    let safe = review_redact(reason);
    let reason = safe.trim();
    if reason.is_empty() {
        return Err("reason is required".into());
    }
    super::kanban_db_connect::check_write(db).map_err(review_error)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(review_error)?;
    let (status, owner, run) = tx
        .query_row(
            "SELECT status,assignee,current_run_id FROM tasks WHERE id=?",
            [id],
            |r| {
                Ok((
                    text(r, "status")?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            },
        )
        .optional()
        .map_err(review_error)?
        .ok_or("task not found")?;
    let run = run
        .filter(|_| status == "running")
        .ok_or("task is not in an active review run")?;
    if expected.is_some_and(|n| n != run) {
        return Err("run_id mismatch".into());
    }
    let claim = review_latest(&tx, id, "claimed", Some(run))
        .map_err(review_error)?
        .unwrap_or_default();
    if claim["source_status"] != "review" {
        return Err("active run was not claimed from review".into());
    }
    let handoff = review_latest(&tx, id, "review_requested", None)
        .map_err(review_error)?
        .ok_or("no prior review_requested event")?;
    let implementer = review_nonblank(&handoff["implementer"])
        .ok_or("review handoff has no valid implementer provenance")?;
    let reviewer = owner
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let next = review_landing(&tx, id).map_err(review_error)?;
    if tx.execute("UPDATE tasks SET status=?,assignee=?,claim_lock=NULL,claim_expires=NULL,worker_pid=NULL,
        worker_started_at=NULL,current_run_id=NULL WHERE id=? AND status='running' AND current_run_id=?",
        params![next,implementer,id,run]).map_err(review_error)?!=1{return Err("task changed during review handoff".into());}
    review_finish(
        &tx,
        id,
        run,
        (next, "changes_requested"),
        Some(reason),
        None,
        now,
    )?;
    append_event(
        &tx,
        id,
        "changes_requested",
        Some(json!({"reason":reason,"implementer":implementer,"reviewer":reviewer,"status":next})),
        Some(run),
        now,
    )
    .map_err(review_error)?;
    tx.commit().map_err(review_error)?;
    Ok(implementer.to_owned())
}
pub fn review_reopen_task(db: &mut Connection, id: &str, now: i64) -> Result<bool> {
    write_txn(db, false, |tx| {
        let active = tx
            .query_row(
                "SELECT current_run_id FROM tasks WHERE id=? AND status='review'",
                [id],
                |r| r.get::<_, Option<i64>>(0),
            )
            .optional()?;
        let Some(run) = active else { return Ok(false) };
        if let Some(n) = run {
            tx.execute("UPDATE task_runs SET status='reclaimed',outcome='reclaimed',summary=coalesce(summary,'invariant recovery on review reopen'),
                ended_at=?,claim_lock=NULL,claim_expires=NULL,worker_pid=NULL WHERE id=? AND task_id=? AND ended_at IS NULL",params![now,n,id])?;
        }
        let next = review_landing(tx, id)?;
        let prev = review_latest(tx, id, "review_requested", None)?.unwrap_or_default();
        let actor = review_nonblank(&prev["implementer"]);
        if tx.execute("UPDATE tasks SET status=?,current_run_id=NULL,claim_lock=NULL,claim_expires=NULL,
            worker_pid=NULL,worker_started_at=NULL,assignee=coalesce(?,assignee) WHERE id=? AND status='review'",
            params![next,actor,id])?!=1{return Err(rusqlite::Error::QueryReturnedNoRows);}
        let payload = match actor {
            Some(name) => Some(json!({"status":next,"implementer":name})),
            None if next == "ready" => None,
            None => Some(json!({"status":next})),
        };
        append_event(tx, id, "review_reopened", payload, None, now)?;
        Ok(true)
    })
}

#[cfg(test)]
mod review_tests {
    use super::*;
    fn board() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        super::super::kanban_db_connect::init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at,assignee,current_run_id,claim_lock,worker_pid,consecutive_failures,block_recurrences)
            VALUES('t','Task','running',0,'editor',10,'locked',12,2,3),('p','Parent','ready',0,'owner',NULL,NULL,NULL,0,0);
            INSERT INTO task_runs(id,task_id,profile,status,started_at) VALUES(10,'t','dev','running',1);").unwrap();
        db
    }
    #[test]
    fn review_cycle_uses_run_actor_and_prior_reviewer() {
        let mut db = board();
        let request = ReviewRequest {
            expected_run_id: Some(10),
            reviewer: Some(" QA "),
            summary: Some("sent\nmore"),
            ..Default::default()
        };
        review_request(&mut db, "t", request, 2, &ReviewLocal).unwrap();
        let e = &list_events(&db, "t").unwrap()[0];
        assert_eq!(
            e.payload,
            json!({"summary":"sent","reviewer":"qa","implementer":"dev"})
        );
        assert_eq!(e.run_id, Some(10));
        db.execute_batch("UPDATE tasks SET status='running',current_run_id=11 WHERE id='t';
            INSERT INTO task_runs(id,task_id,profile,status,started_at) VALUES(11,'t','qa','running',3)").unwrap();
        assert!(review_request_changes(&mut db, "t", "fix", Some(11), 3).is_err());
        append_event(
            &db,
            "t",
            "claimed",
            Some(json!({"source_status":"review"})),
            Some(11),
            3,
        )
        .unwrap();
        assert!(review_request_changes(&mut db, "t", "fix", Some(12), 4).is_err());
        assert_eq!(
            review_request_changes(&mut db, "t", "fix", Some(11), 4).unwrap(),
            "dev"
        );
        assert!(db.query_row("SELECT status='ready' AND assignee='dev' AND current_run_id IS NULL AND consecutive_failures=2 AND block_recurrences=3 FROM tasks WHERE id='t'",[],|r|r.get::<_,bool>(0)).unwrap());
        review_request(&mut db, "t", ReviewRequest::default(), 5, &ReviewLocal).unwrap();
        assert_eq!(
            list_events(&db, "t").unwrap().last().unwrap().payload["reviewer"],
            "qa"
        );
        db.execute_batch("INSERT INTO task_links VALUES('p','t')")
            .unwrap();
        assert!(review_reopen_task(&mut db, "t", 6).unwrap());
        assert!(db
            .query_row(
                "SELECT status='todo' AND assignee='dev' FROM tasks WHERE id='t'",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap());
        assert!(!review_reopen_task(&mut db, "t", 7).unwrap());
    }
    #[test]
    fn missing_guards_preserve_claim() {
        let mut db = board();
        for req in [
            ReviewRequest::default(),
            ReviewRequest {
                expected_run_id: Some(20),
                force: true,
                ..Default::default()
            },
            ReviewRequest {
                expected_run_id: Some(10),
                metadata: Some(json!({"artifacts":["file"]})),
                ..Default::default()
            },
        ] {
            assert!(review_request(&mut db, "t", req, 3, &ReviewLocal).is_err());
        }
        db.execute("UPDATE tasks SET goal_mode=1 WHERE id='t'", [])
            .unwrap();
        assert!(review_request(
            &mut db,
            "t",
            ReviewRequest {
                force: true,
                ..Default::default()
            },
            4,
            &ReviewLocal
        )
        .is_err());
        assert!(db
            .query_row(
                "SELECT current_run_id=10 AND claim_lock='locked' FROM tasks WHERE id='t'",
                [],
                |r| r.get::<_, bool>(0)
            )
            .unwrap());
        assert!(list_events(&db, "t").unwrap().is_empty());
    }
    #[test]
    fn synthetic_run_does_not_invent_implementer() {
        let mut db = board();
        let req = ReviewRequest {
            summary: Some("token=private"),
            metadata: Some(json!({"nested":[{"password":"private"}]})),
            reviewer: Some("owner"),
            ..Default::default()
        };
        review_request(&mut db, "p", req, 9, &ReviewLocal).unwrap();
        assert!(db.query_row("SELECT profile IS NULL AND started_at=ended_at AND summary='[REDACTED]' AND instr(metadata,'private')=0 FROM task_runs WHERE task_id='p'",[],|r|r.get::<_,bool>(0)).unwrap());
        assert!(list_events(&db, "p").unwrap()[0].payload["implementer"].is_null());
    }
}

fn life_pending(db: &Connection, id: &str) -> Result<Vec<String>> {
    let mut q = db.prepare(
        "SELECT t.id FROM tasks t JOIN task_links l ON l.parent_id=t.id
        WHERE l.child_id=? AND t.status NOT IN ('done','archived') ORDER BY t.id",
    )?;
    let rows = q.query_map([id], |r| r.get(0))?;
    rows.collect()
}
pub fn life_claim_ttl(ttl: Option<i64>) -> i64 {
    ttl.map(|n| n.max(1)).unwrap_or_else(|| {
        std::env::var("AMATERAS_KANBAN_CLAIM_TTL_SECONDS")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|&n| n >= 1)
            .unwrap_or(super::kanban_constants::DEFAULT_CLAIM_TTL_SECONDS)
    })
}
fn life_claimer() -> String {
    let host = ["HOSTNAME", "COMPUTERNAME"]
        .into_iter()
        .find_map(|k| {
            std::env::var(k).ok().filter(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
            })
        })
        .unwrap_or_else(|| "unknown".into());
    format!("{host}:{}", std::process::id())
}
pub fn claim_task(
    db: &mut Connection,
    id: &str,
    ttl: Option<i64>,
    claimer: Option<&str>,
    expect_assignee: Option<&str>,
    now: i64,
) -> Result<Option<Value>> {
    life_claim(db, id, ttl, (claimer, expect_assignee), now, false, |_| {
        Ok(None)
    })
}
pub fn claim_review_task(
    db: &mut Connection,
    id: &str,
    ttl: Option<i64>,
    claimer: Option<&str>,
    expect_assignee: Option<&str>,
    now: i64,
) -> Result<Option<Value>> {
    life_claim(db, id, ttl, (claimer, expect_assignee), now, true, |_| {
        Ok(None)
    })
}
/// The optional local workspace preparer runs after the successful state change and before commit.
/// Failure rolls back the claim, attempt and event together. No worker is launched here.
pub(super) fn life_claim(
    db: &mut Connection,
    id: &str,
    ttl: Option<i64>,
    (claimer, expect_assignee): (Option<&str>, Option<&str>),
    now: i64,
    review: bool,
    prepare: impl FnOnce(&Value) -> Result<Option<String>>,
) -> Result<Option<Value>> {
    let lock = claimer
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(life_claimer);
    let expires = now
        .checked_add(life_claim_ttl(ttl))
        .ok_or_else(|| rusqlite::Error::InvalidParameterName("claim expiry overflow".into()))?;
    let source = if review { "review" } else { "ready" };
    write_txn(db, false, |tx| {
        if !life_pending(tx, id)?.is_empty() {
            if review {
                if tx.execute("UPDATE tasks SET status='todo' WHERE id=? AND status='review' AND claim_lock IS NULL",[id])?==1{
                    append_event(tx,id,"dependency_wait",Some(json!({"reason":"parent_reopened","source_status":"review"})),None,now)?;
                }
            } else {
                tx.execute(
                    "UPDATE tasks SET status='todo' WHERE id=? AND status='ready'",
                    [id],
                )?;
                append_event(
                    tx,
                    id,
                    "claim_rejected",
                    Some(json!({"reason":"parents_not_done"})),
                    None,
                    now,
                )?;
            }
            return Ok(None);
        }
        if tx.execute("UPDATE tasks SET status='running',claim_lock=?1,claim_expires=?2,started_at=COALESCE(started_at,?3)
            WHERE id=?4 AND status=?5 AND claim_lock IS NULL AND (?6 IS NULL OR assignee=?6)",
            params![lock,expires,now,id,source,expect_assignee])?!=1{return Ok(None);}
        tx.execute("UPDATE task_runs SET status='reclaimed',outcome='reclaimed',
            summary=COALESCE(summary,'invariant recovery on re-claim'),ended_at=?1,claim_lock=NULL,claim_expires=NULL,worker_pid=NULL
            WHERE id=(SELECT current_run_id FROM tasks WHERE id=?2) AND task_id=?2 AND ended_at IS NULL",params![now,id])?;
        tx.execute("INSERT INTO task_runs(task_id,profile,step_key,status,claim_lock,claim_expires,max_runtime_seconds,started_at)
            SELECT id,assignee,current_step_key,'running',claim_lock,claim_expires,max_runtime_seconds,? FROM tasks WHERE id=?",params![now,id])?;
        let run = tx.last_insert_rowid();
        tx.execute(
            "UPDATE tasks SET current_run_id=? WHERE id=?",
            params![run, id],
        )?;
        let mut task = super::kanban_db_context::rows(tx, "SELECT * FROM tasks WHERE id=?", [id])?
            .pop()
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let mut payload = json!({"lock":lock,"expires":expires,"run_id":run,"assignee":task["assignee"],
            "model_override":task["model_override"],"provider_override":task["provider_override"]});
        if review {
            payload["source_status"] = json!("review");
        }
        append_event(tx, id, "claimed", Some(payload), Some(run), now)?;
        if let Some(path) = prepare(&task)? {
            if tx.execute("UPDATE tasks SET workspace_path=? WHERE id=? AND current_run_id=? AND claim_lock=?",params![path,id,run,lock])?!=1{
                return Err(rusqlite::Error::StatementChangedRows(0));
            }
            task["workspace_path"] = json!(path);
        }
        Ok(Some(task))
    })
}
pub fn promote_task(
    db: &mut Connection,
    id: &str,
    actor: &str,
    reason: Option<&str>,
    dry_run: bool,
    now: i64,
) -> Result<(bool, Option<String>)> {
    let check = |tx: &Connection| -> Result<(bool, Option<String>)> {
        let status = tx
            .query_row("SELECT status FROM tasks WHERE id=?", [id], |r| {
                r.get::<_, String>(0)
            })
            .optional()?;
        let Some(status) = status else {
            return Ok((false, Some(format!("task {id} not found"))));
        };
        if !matches!(status.as_str(), "todo" | "blocked") {
            return Ok((
                false,
                Some(format!(
                    "task {id} is '{status}'; promote only applies to 'todo' or 'blocked'"
                )),
            ));
        }
        let pending = life_pending(tx, id)?;
        if !pending.is_empty() {
            return Ok((false,Some(format!("unsatisfied parent dependencies: {} (the ready -> running claim re-checks parents, so promotion cannot bypass them; complete the parents or drop the link with \x60amateras kanban unlink <parent_id> {id}\x60)",pending.join(", ")))));
        }
        if !dry_run {
            if tx.execute(
                "UPDATE tasks SET status='ready' WHERE id=? AND status IN ('todo','blocked')",
                [id],
            )? != 1
            {
                return Ok((
                    false,
                    Some(format!("task {id} status changed during promotion")),
                ));
            }
            append_event(
                tx,
                id,
                "promoted_manual",
                Some(json!({"actor":actor,"reason":reason})),
                None,
                now,
            )?;
        }
        Ok((true, None))
    };
    if dry_run {
        check(db)
    } else {
        write_txn(db, false, check)
    }
}
/// An authorized host must bind permission to the recorded claim and process identity,
/// then revalidate host locality and process birth immediately before acting.
pub trait LifeArchiveHost {
    fn authorize_termination(&self, id: &str, snapshot: &Value) -> bool;
    fn terminate_local(&mut self, id: &str, snapshot: &Value) -> Value;
    fn cleanup(&mut self, db: &mut Connection, id: &str);
}
pub fn archive_task(db: &mut Connection, id: &str, now: i64) -> Result<bool> {
    life_archive_with_host(db, id, now, None)
}
pub fn life_archive_with_host(
    db: &mut Connection,
    id: &str,
    now: i64,
    mut host: Option<&mut dyn LifeArchiveHost>,
) -> Result<bool> {
    let snapshot = write_txn(db, false, |tx| {
        let Some(task) = super::kanban_db_context::rows(
            tx,
            "SELECT status,claim_lock,current_run_id,worker_pid,worker_started_at
            FROM tasks WHERE id=? AND status!='archived'",
            [id],
        )?
        .pop() else {
            return Ok(None);
        };
        let running = task["status"] == "running";
        if running
            && !task["worker_pid"].is_null()
            && !host
                .as_deref()
                .is_some_and(|h| h.authorize_termination(id, &task))
        {
            return Err(rusqlite::Error::InvalidParameterName(
                "running worker requires an authorized termination host".into(),
            ));
        }
        if tx.execute(
            "UPDATE tasks SET status='archived',claim_lock=NULL,claim_expires=NULL,worker_pid=NULL,
            worker_started_at=NULL,current_run_id=NULL WHERE id=? AND status!='archived'",
            [id],
        )? != 1
        {
            return Ok(None);
        }
        let run = task["current_run_id"].as_i64();
        if let Some(r) = run {
            tx.execute("UPDATE task_runs SET status='reclaimed',outcome='reclaimed',summary='task archived with run still active',
                error=NULL,metadata=NULL,ended_at=?,claim_expires=NULL WHERE id=? AND task_id=? AND ended_at IS NULL",params![now,r,id])?;
        }
        append_event(tx, id, "archived", None, run, now)?;
        Ok(Some(task))
    })?;
    let Some(task) = snapshot else {
        return Ok(false);
    };
    if task["status"] == "running" {
        let result = match host.as_deref_mut() {
            Some(h) if !task["worker_pid"].is_null() => h.terminate_local(id, &task),
            _ => json!({"signalled":false,"reason":"no_worker_pid"}),
        };
        write_txn(db, false, |tx| {
            append_event(
                tx,
                id,
                "archive_worker_termination",
                Some(result),
                task["current_run_id"].as_i64(),
                now,
            )
        })?;
    }
    recompute_ready(db, now, None)?;
    if let Some(h) = host {
        h.cleanup(db, id);
    }
    Ok(true)
}
pub fn delete_archived_task(db: &mut Connection, id: &str) -> Result<bool> {
    write_txn(db, false, |tx| {
        let archived: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND status='archived')",
            [id],
            |r| r.get(0),
        )?;
        if !archived {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM task_links WHERE parent_id=?1 OR child_id=?1",
            [id],
        )?;
        for table in [
            "task_comments",
            "task_events",
            "task_runs",
            "kanban_notify_subs",
        ] {
            tx.execute(&format!("DELETE FROM {table} WHERE task_id=?"), [id])?;
        }
        Ok(tx.execute("DELETE FROM tasks WHERE id=? AND status='archived'", [id])? == 1)
    })
}

#[cfg(test)]
mod life_db_tests {
    use super::*;
    #[test]
    fn claim_rechecks_and_rolls_back() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(SCHEMA_SQL)?;
        db.execute_batch("INSERT INTO tasks(id,title,created_at,status,assignee) VALUES('a','A',1,'ready','x'),('b','B',2,'ready','y');
            INSERT INTO task_links VALUES('a','b')")?;
        assert!(claim_task(&mut db, "b", None, Some("test"), None, 10)?.is_none());
        assert!(!promote_task(&mut db, "b", "admin", None, true, 11)?.0);
        assert!(claim_task(&mut db, "a", None, None, Some("y"), 12)?.is_none());
        assert!(
            life_claim(&mut db, "a", None, (None, None), 13, false, |_| Err(
                rusqlite::Error::InvalidQuery
            ))
            .is_err()
        );
        assert!(list_events(&db, "a")?.is_empty());
        let a = claim_task(&mut db, "a", Some(0), Some("local:1"), Some("x"), 14)?.unwrap();
        assert_eq!(a["claim_expires"], 15);
        assert!(claim_task(&mut db, "a", None, None, None, 15)?.is_none());
        assert_eq!(
            db.query_row("SELECT count(*) FROM task_runs", [], |r| r.get::<_, i64>(0))?,
            1
        );
        assert!(!delete_archived_task(&mut db, "a")?);
        assert!(archive_task(&mut db, "a", 20)?);
        assert!(!archive_task(&mut db, "a", 21)?);
        assert_eq!(
            db.query_row("SELECT status FROM tasks WHERE id='b'", [], |r| r
                .get::<_, String>(0))?,
            "ready"
        );
        assert!(delete_archived_task(&mut db, "a")?);
        assert!(parent_ids(&db, "b")?.is_empty());
        assert!(list_events(&db, "a")?.is_empty());
        Ok(())
    }
    #[test]
    fn no_release_without_authorized_host() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(SCHEMA_SQL)?;
        db.execute_batch("INSERT INTO tasks(id,title,created_at,status,worker_pid) VALUES('a','A',1,'running',7)")?;
        assert!(archive_task(&mut db, "a", 2).is_err());
        assert!(list_events(&db, "a")?.is_empty());
        assert_eq!(
            db.query_row("SELECT worker_pid FROM tasks WHERE id='a'", [], |r| r
                .get::<_, i64>(0))?,
            7
        );
        Ok(())
    }
}
