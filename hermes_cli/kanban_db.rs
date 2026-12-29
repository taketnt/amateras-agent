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


/// Copy the routing metadata and start at the child's current event cursor.
pub(super) fn inherit_notify_subs(
    db: &Connection, child: &str, parents: &[String], now: i64,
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

fn normalize_model(model: Option<&str>, provider: Option<&str>)
    -> std::result::Result<(Option<String>, Option<String>), String>
{
    let clean = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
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
        return Err(format!("toolset names cannot be used as skills: {}", invalid.join(", ")));
    }
    Ok(Some(names))
}

fn creation_project(db: &Connection, input: &Value) -> std::result::Result<Option<Value>, String> {
    let meta = &input["board_meta"];
    let board_id = meta["project_id"].as_str().map(str::trim);
    let key = input["project_id"].as_str()
        .or_else(|| if input["workspace_kind"] == "scratch" { None } else { board_id })
        .map(str::trim).filter(|s| !s.is_empty());
    let Some(key) = key else { return Ok(None) };
    let owner = meta["project_profile"].as_str()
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
        let source = super::kanban_db_context::rows(db, "SELECT id,project_id,workspace_kind,workspace_path,branch_name FROM tasks WHERE id=?", [id])
            .map_err(|e| e.to_string())?.pop();
        if let Some(task) = source {
            return Ok(super::kanban_db_project_link::project_from_source_task(
                &task, key, input["workspace_kind"].as_str(), input["workspace_path"].as_str()
            ).map(|(p, _)| p));
        }
    }
    Ok(None)
}

/// Create a task, its initial events, dependencies and subscriptions as a single write.
pub fn create_task(db: &mut Connection, input: &Value, now: i64) -> std::result::Result<String, String> {
    let s = |k: &str| input[k].as_str();
    let contract = super::kanban_pr_acceptance::validate_contract(s("completion_contract"))?;
    let (model, provider) = normalize_model(s("model_override"), s("provider_override"))?;
    let effort = s("reasoning_effort").map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    if let Some(v) = effort.as_deref() {
        if !matches!(v, "none"|"minimal"|"low"|"medium"|"high"|"xhigh"|"max"|"ultra"|"persistent") {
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
    let parents: Vec<String> = input["parents"].as_array().into_iter().flatten()
        .filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned).collect();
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


fn would_cycle(db:&Connection,parent_id:&str,child_id:&str)->Result<bool>{
    // UNION deduplicates visited nodes even if an older board already has cycles.
    db.query_row("WITH RECURSIVE descendants(id) AS (
        SELECT ?1 UNION SELECT links.child_id FROM task_links links
        JOIN descendants d ON links.parent_id=d.id
    ) SELECT EXISTS(SELECT 1 FROM descendants WHERE id=?2)",[child_id,parent_id],|r|r.get(0))
}

/// Add an edge atomically, returning true only for a ready -> todo transition.
/// A running child may acquire a dependency only from its own current run.
pub fn link_tasks(db:&mut Connection,parent_id:&str,child_id:&str,expected_child_run_id:Option<i64>,now:i64)
    ->std::result::Result<bool,String>{
    if parent_id==child_id{return Err("a task cannot depend on itself".into());}
    let sql_err=|e:rusqlite::Error|e.to_string();
    super::kanban_db_connect::check_write(db).map_err(sql_err)?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(sql_err)?;
    let parent=tx.query_row("SELECT status FROM tasks WHERE id=?",[parent_id],|r|text(r,"status"))
        .optional().map_err(sql_err)?;
    let child=tx.query_row("SELECT status,current_run_id FROM tasks WHERE id=?",[child_id],
        |r|Ok((text(r,"status")?,r.get::<_,Option<i64>>(1)?))).optional().map_err(sql_err)?;
    let (parent_status,(status,current_run_id))=match (parent,child){
        (Some(p),Some(c))=>(p,c),
        (None,None)=>return Err(format!("unknown task(s): {parent_id}, {child_id}")),
        (None,_)=>return Err(format!("unknown task(s): {parent_id}")),
        (_,None)=>return Err(format!("unknown task(s): {child_id}")),
    };
    if status=="running"&&(expected_child_run_id.is_none()||expected_child_run_id!=current_run_id){
        return Err(format!("cannot link {parent_id} -> {child_id}: child is already running"));
    }
    if would_cycle(&tx,parent_id,child_id).map_err(sql_err)?{
        return Err(format!("linking {parent_id} -> {child_id} would create a cycle"));
    }
    tx.execute("INSERT OR IGNORE INTO task_links(parent_id,child_id) VALUES(?,?)",[parent_id,child_id]).map_err(sql_err)?;
    let gated=!matches!(parent_status.as_str(),"done"|"archived")&&
        tx.execute("UPDATE tasks SET status='todo' WHERE id=? AND status='ready'",[child_id]).map_err(sql_err)?==1;
    if gated{
        append_event(&tx,child_id,"dependency_wait",
            Some(json!({"reason":"parent_not_done","demoted":true,"parent":parent_id})),None,now).map_err(sql_err)?;
    }
    append_event(&tx,child_id,"linked",Some(json!({"parent":parent_id,"child":child_id})),None,now).map_err(sql_err)?;
    // Late links inherit routing only, never the parent's session or historical events.
    inherit_notify_subs(&tx,child_id,&[parent_id.to_owned()],now).map_err(sql_err)?;
    tx.commit().map_err(sql_err)?;
    Ok(gated)
}

pub fn unlink_tasks(db:&mut Connection,parent_id:&str,child_id:&str,now:i64)->Result<bool>{
    let removed=write_txn(db,false,|db|{
        let deleted=db.execute("DELETE FROM task_links WHERE parent_id=? AND child_id=?",[parent_id,child_id])?>0;
        if deleted{
            append_event(db,child_id,"unlinked",Some(json!({"parent":parent_id,"child":child_id})),None,now)?;
        }
        Ok(deleted)
    })?;
    if removed{recompute_ready(db,now,None)?;}
    Ok(removed)
}

pub fn parent_ids(db:&Connection,task_id:&str)->Result<Vec<String>>{
    let mut st=db.prepare("SELECT parent_id FROM task_links WHERE child_id=? ORDER BY parent_id")?;
    let rows=st.query_map([task_id],|r|r.get(0))?;
    rows.collect()
}
pub fn child_ids(db:&Connection,task_id:&str)->Result<Vec<String>>{
    let mut st=db.prepare("SELECT child_id FROM task_links WHERE parent_id=? ORDER BY child_id")?;
    let rows=st.query_map([task_id],|r|r.get(0))?;
    rows.collect()
}

#[cfg(test)]
mod dependency_tests{
    use super::*;
    fn board()->Connection{
        let mut db=Connection::open_in_memory().unwrap();
        super::super::kanban_db_connect::init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,current_run_id,created_at) VALUES
            ('a','A','ready',NULL,1),('b','B','ready',NULL,1),('c','C','ready',NULL,1),
            ('x','X','running',41,1),('d','D','done',NULL,1),('z','Z','archived',NULL,1);").unwrap();
        db
    }
    #[test]fn dependencies_demote_once_and_restore_after_last_parent(){
        let mut db=board();
        assert!(link_tasks(&mut db,"b","c",None,1).unwrap());
        assert!(!link_tasks(&mut db,"a","c",None,2).unwrap());
        assert!(!link_tasks(&mut db,"a","c",None,3).unwrap());
        assert_eq!(parent_ids(&db,"c").unwrap(),vec!["a","b"]);
        assert_eq!(child_ids(&db,"b").unwrap(),vec!["c"]);
        let events=list_events(&db,"c").unwrap();
        assert_eq!(events.len(),4);
        assert_eq!(events[0].payload,json!({"reason":"parent_not_done","demoted":true,"parent":"b"}));
        assert!(unlink_tasks(&mut db,"a","c",4).unwrap());
        assert_eq!(list_events(&db,"c").unwrap().last().unwrap().kind,"unlinked");
        assert!(unlink_tasks(&mut db,"b","c",5).unwrap());
        assert!(!unlink_tasks(&mut db,"b","c",6).unwrap());
        assert_eq!(list_events(&db,"c").unwrap().last().unwrap().kind,"promoted");
        assert!(!link_tasks(&mut db,"d","c",None,7).unwrap());
        assert!(!link_tasks(&mut db,"z","c",None,8).unwrap());
    }
    #[test]fn guard_cycle_run_and_scope(){
        let mut db=board();
        assert!(link_tasks(&mut db,"a","a",None,1).is_err());
        assert_eq!(link_tasks(&mut db,"missing","other",None,1).unwrap_err(),"unknown task(s): missing, other");
        link_tasks(&mut db,"a","b",None,1).unwrap();
        link_tasks(&mut db,"b","c",None,2).unwrap();
        assert!(link_tasks(&mut db,"c","a",None,3).unwrap_err().contains("cycle"));
        assert!(parent_ids(&db,"a").unwrap().is_empty());
        for run in [None,Some(40)]{assert!(link_tasks(&mut db,"a","x",run,4).is_err());}
        assert!(!link_tasks(&mut db,"a","x",Some(41),5).unwrap());
        super::super::kanban_db_connect::delegated_scope(true,||{
            assert!(link_tasks(&mut db,"b","x",Some(41),6).is_err());
            assert!(unlink_tasks(&mut db,"a","x",7).is_err());
        });
        assert_eq!(parent_ids(&db,"x").unwrap(),vec!["a"]);
    }
    #[test]fn inherit_delivery_without_replaying_history(){
        let mut db=board();
        db.execute_batch("INSERT INTO kanban_notify_subs(task_id,platform,chat_id,thread_id,user_id,user_id_alt,
            chat_type,notifier_profile,delivery_mode,delivery_metadata,created_at)
            VALUES('a','slack','room','thread','u','alt','dm','profile','notify+wake','data',0);").unwrap();
        add_comment(&mut db,"b","author","past",1).unwrap();
        link_tasks(&mut db,"a","b",None,2).unwrap();
        let cursor:i64=db.query_row("SELECT last_event_id FROM kanban_notify_subs WHERE task_id='b'
            AND platform='slack' AND chat_id='room' AND thread_id='thread' AND user_id='u' AND user_id_alt='alt'
            AND chat_type='dm' AND notifier_profile='profile' AND delivery_mode='notify+wake'
            AND delivery_metadata='data' AND created_at=2",[],|r|r.get(0)).unwrap();
        assert_eq!(cursor,list_events(&db,"b").unwrap().last().unwrap().id);
        link_tasks(&mut db,"a","b",None,3).unwrap();
        assert_eq!(cursor,db.query_row("SELECT last_event_id FROM kanban_notify_subs WHERE task_id='b'",[],|r|r.get::<_,i64>(0)).unwrap());
    }
    #[test]fn subscription_failure_rolls_back_link_and_events(){
        let mut db=board();
        db.execute_batch("DROP TABLE kanban_notify_subs").unwrap();
        assert!(link_tasks(&mut db,"a","b",None,1).is_err());
        assert!(parent_ids(&db,"b").unwrap().is_empty());
        assert!(list_events(&db,"b").unwrap().is_empty());
        assert_eq!(db.query_row("SELECT status FROM tasks WHERE id='b'",[],|r|r.get::<_,String>(0)).unwrap(),"ready");
    }
}


/// Optional, explicit post-commit observer. The host supplies the board scope.
/// The event carries field names only, never model or provider values.
pub type TaskUpdateObserver<'a>=dyn FnMut(&str,&Value)+'a;
fn notify_assignment_update(db:&Connection,task_id:&str,fields:&[&str],observer:Option<&mut TaskUpdateObserver<'_>>){
    let Some(observe)=observer else{return};
    let Ok((assignee,run))=db.query_row("SELECT assignee,current_run_id FROM tasks WHERE id=?",[task_id],
        |row|Ok((row.get::<_,Option<String>>(0)?,row.get::<_,Option<i64>>(1)?))) else{return};
    let event=json!({"task_id":task_id,"assignee":assignee,"run_id":run,"changed_fields":fields});
    // An optional listener cannot invalidate a mutation already committed.
    let _=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||observe("on_kanban_task_updated",&event)));
}
pub fn assign_task(db:&mut Connection,task_id:&str,profile:Option<&str>,now:i64)->std::result::Result<bool,String>{
    assign_task_with_observer(db,task_id,profile,now,None)
}
pub fn assign_task_with_observer(db:&mut Connection,task_id:&str,profile:Option<&str>,now:i64,
    observer:Option<&mut TaskUpdateObserver<'_>>)->std::result::Result<bool,String>{
    let profile=profile.map(|p|p.trim().to_lowercase());
    if profile.as_deref()==Some(""){return Err("profile name cannot be empty".into());}
    let sql_err=|e:rusqlite::Error|e.to_string();
    super::kanban_db_connect::check_write(db).map_err(sql_err)?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(sql_err)?;
    let row=tx.query_row("SELECT status,claim_lock IS NOT NULL,assignee FROM tasks WHERE id=?",[task_id],
        |r|Ok((text(r,"status")?,r.get::<_,bool>(1)?,r.get::<_,Option<String>>(2)?))).optional().map_err(sql_err)?;
    let Some((status,claimed,old))=row else{return Ok(false)};
    if status=="running"&&claimed{
        return Err(format!("cannot reassign {task_id}: currently running (claimed). Wait for completion or reclaim the stale lock first."));
    }
    // An idempotent assignment must not clear the per-assignee failure breaker.
    let sql=if old!=profile{
        "UPDATE tasks SET assignee=?,consecutive_failures=0,last_failure_error=NULL WHERE id=?"
    }else{"UPDATE tasks SET assignee=? WHERE id=?"};
    tx.execute(sql,params![profile,task_id]).map_err(sql_err)?;
    append_event(&tx,task_id,"assigned",Some(json!({"assignee":profile,"from":old})),None,now).map_err(sql_err)?;
    tx.commit().map_err(sql_err)?;
    notify_assignment_update(db,task_id,&["assignee"],observer);
    Ok(true)
}

/// Changing a running task's override affects its next dispatch only.
pub fn set_model_override(db:&mut Connection,task_id:&str,model:Option<&str>,provider:Option<&str>,now:i64)
    ->std::result::Result<bool,String>{
    set_model_override_with_observer(db,task_id,model,provider,now,None)
}
pub fn set_model_override_with_observer(db:&mut Connection,task_id:&str,model:Option<&str>,provider:Option<&str>,
    now:i64,observer:Option<&mut TaskUpdateObserver<'_>>)->std::result::Result<bool,String>{
    let (model,provider)=normalize_model(model,provider)?;
    let sql_err=|e:rusqlite::Error|e.to_string();
    super::kanban_db_connect::check_write(db).map_err(sql_err)?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(sql_err)?;
    let status=tx.query_row("SELECT status FROM tasks WHERE id=?",[task_id],|r|text(r,"status")).optional().map_err(sql_err)?;
    match status.as_deref(){
        None=>return Ok(false),
        Some("archived")=>return Err(format!("cannot set model override on archived task {task_id}")),
        _=>{}
    }
    tx.execute("UPDATE tasks SET model_override=?,provider_override=? WHERE id=?",params![model,provider,task_id]).map_err(sql_err)?;
    append_event(&tx,task_id,"model_override_set",Some(json!({"model":model,"provider":provider})),None,now).map_err(sql_err)?;
    tx.commit().map_err(sql_err)?;
    notify_assignment_update(db,task_id,&["model_override","provider_override"],observer);
    Ok(true)
}

#[cfg(test)]
mod assignment_tests{
    use super::*;
    fn board()->Connection{
        let mut db=Connection::open_in_memory().unwrap();
        super::super::kanban_db_connect::init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,assignee,claim_lock,current_run_id,consecutive_failures,last_failure_error,created_at) VALUES
            ('a','A','ready','dev',NULL,NULL,2,'failed',0),
            ('r','R','running','dev','lock',42,1,'failure',0),
            ('z','Z','archived','dev',NULL,NULL,0,NULL,0)").unwrap();
        db
    }
    #[test]fn assignment_keeps_same_profile_breaker_and_records_handoff(){
        let mut db=board();
        assert!(assign_task(&mut db,"a",Some(" DEV "),1).unwrap());
        let state=|db:&Connection|db.query_row("SELECT assignee,consecutive_failures,last_failure_error FROM tasks WHERE id='a'",[],
            |r|Ok((r.get::<_,Option<String>>(0)?,r.get::<_,i64>(1)?,r.get::<_,Option<String>>(2)?))).unwrap();
        assert_eq!(state(&db),(Some("dev".into()),2,Some("failed".into())));
        assert!(assign_task(&mut db,"a",Some("Closer"),2).unwrap());
        assert_eq!(state(&db),(Some("closer".into()),0,None));
        assert!(assign_task(&mut db,"a",None,3).unwrap());
        let events=list_events(&db,"a").unwrap();
        assert_eq!(events[0].payload,json!({"assignee":"dev","from":"dev"}));
        assert_eq!(events[1].payload,json!({"assignee":"closer","from":"dev"}));
        assert_eq!(events[2].payload,json!({"assignee":null,"from":"closer"}));
        assert!(!assign_task(&mut db,"absent",None,4).unwrap());
        assert!(assign_task(&mut db,"a",Some(" "),5).is_err());
    }
    #[test]fn model_changes_do_not_steal_a_claim(){
        let mut db=board();
        assert!(assign_task(&mut db,"r",None,1).is_err());
        assert!(set_model_override(&mut db,"z",Some("m"),None,1).is_err());
        assert!(set_model_override(&mut db,"r",None,Some("anthropic"),1).is_err());
        let mut notice=Value::Null;
        {
            let mut observer=|name:&str,v:&Value|notice=json!([name,v]);
            assert!(set_model_override_with_observer(&mut db,"r",Some(" m "),Some(" anthropic "),2,Some(&mut observer)).unwrap());
        }
        assert_eq!(notice,json!(["on_kanban_task_updated",{"task_id":"r","assignee":"dev","run_id":42,"changed_fields":["model_override","provider_override"]}]));
        assert!(db.query_row("SELECT claim_lock='lock' AND current_run_id=42 AND status='running' AND model_override='m' AND provider_override='anthropic' FROM tasks WHERE id='r'",[],|r|r.get::<_,bool>(0)).unwrap());
        assert!(set_model_override(&mut db,"r",None,None,3).unwrap());
        let events=list_events(&db,"r").unwrap();
        assert_eq!(events.len(),2);
        assert_eq!(events[1].kind,"model_override_set");
        assert_eq!(events[1].payload,json!({"model":null,"provider":null}));
    }
    #[test]fn assignment_rollback_and_delegation(){
        let mut db=board();
        super::super::kanban_db_connect::delegated_scope(true,||{
            assert!(assign_task(&mut db,"a",None,1).is_err());
            assert!(set_model_override(&mut db,"a",None,None,1).is_err());
        });
        db.execute_batch("DROP TABLE task_events").unwrap();
        assert!(assign_task(&mut db,"a",None,2).is_err());
        assert!(set_model_override(&mut db,"a",Some("m"),None,2).is_err());
        assert!(db.query_row("SELECT assignee='dev' AND consecutive_failures=2 AND model_override IS NULL FROM tasks WHERE id='a'",[],|r|r.get::<_,bool>(0)).unwrap());
    }
}


#[cfg(test)]
mod task_creation_tests {
    use super::*;
    use super::super::kanban_db_connect::{delegated_scope, init_db};

    #[test]
    fn dependencies_and_creation_are_atomic() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        let p = create_task(&mut db, &json!({"title":"parent","tenant":"east","session_id":"s"}), 1).unwrap();
        db.execute("INSERT INTO kanban_notify_subs(task_id,platform,chat_id,created_at,chat_type) VALUES(?,'slack','c',1,'group')", [&p]).unwrap();
        let new = json!({"title":" child ","parents":[p,p],"creator_task_id":p,"skills":["alpha"," alpha "],
            "assignee":"Alice","idempotency_key":"a"});
        let id = create_task(&mut db, &new, 2).unwrap();
        assert_eq!(create_task(&mut db,&new,3).unwrap(), id);
        assert_eq!(parent_ids(&db,&id).unwrap(), vec![p]);
        assert!(db.query_row("SELECT status='todo' AND tenant='east' AND session_id='s' AND title='child'
            AND assignee='alice' AND skills='[\"alpha\"]' FROM tasks WHERE id=?", [&id], |r|r.get::<_,bool>(0)).unwrap());
        assert!(db.query_row("SELECT chat_type='group' AND last_event_id=(SELECT max(id) FROM task_events WHERE task_id=?1)
            FROM kanban_notify_subs WHERE task_id=?1", [&id], |r|r.get::<_,bool>(0)).unwrap());
        let before = list_events(&db,&id).unwrap();
        assert_eq!(before.len(),2);
        assert_eq!(before[1].kind,"dependency_wait");
        db.execute_batch("CREATE TRIGGER stop_event BEFORE INSERT ON task_events BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
        assert!(create_task(&mut db,&json!({"title":"bad"}),4).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    }

    #[test]
    fn creation_rejects_invalid_and_delegated_requests() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        for bad in [
            json!({"title":" "}),json!({"title":"t","skills":["web"]}),
            json!({"title":"t","parents":["missing"]}),json!({"title":"t","provider_override":"p"}),
            json!({"title":"t","completion_contract":"invalid"}),
        ] {
            assert!(create_task(&mut db,&bad,1).is_err());
        }
        let input = json!({"title":"t","initial_status":"blocked","workspace_kind":"dir",
            "board_meta":{"default_workdir":"/repo"}});
        assert!(delegated_scope(true,||create_task(&mut db,&input,1)).is_err());
        let id = create_task(&mut db,&input,2).unwrap();
        assert_eq!(list_events(&db,&id).unwrap()[1].kind,"blocked");
        assert_eq!(db.query_row("SELECT workspace_path FROM tasks WHERE id=?", [&id], |r|r.get::<_,String>(0)).unwrap(),"/repo");
    }
}
