//! Dashboard queries on a caller-authorized, board-scoped Kanban database.
use rusqlite::{params, types::ValueRef, Connection, Params, Result, TransactionBehavior};
use serde_json::{json, Value};

pub const BOARD_COLUMNS: [&str; 8] = [
    "triage",
    "todo",
    "scheduled",
    "ready",
    "running",
    "blocked",
    "review",
    "done",
];

pub fn dashboard_author(session: &Value, client: Option<&str>, host: &str) -> String {
    if session["provider"] != "session-token" {
        for field in ["display_name", "user_id"] {
            if let Some(name) = session[field]
                .as_str()
                .and_then(|s| s.split('@').next())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return name.into();
            }
        }
    }
    client
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if host.trim().is_empty() {
                "dashboard"
            } else {
                host.trim()
            }
        })
        .into()
}

fn rows(db: &Connection, sql: &str, args: impl Params) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(sql)?;
    let data = stmt.query_map(args, |row| {
        let mut object = json!({});
        for (i, name) in row.as_ref().column_names().iter().copied().enumerate() {
            if matches!(name, "claim_lock" | "idempotency_key") {
                continue;
            }
            object[name] = match row.get_ref(i)? {
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(n) => json!(n),
                ValueRef::Text(bytes) if matches!(name, "payload" | "metadata" | "skills") => {
                    serde_json::from_slice(bytes)
                        .unwrap_or_else(|_| json!(String::from_utf8_lossy(bytes)))
                }
                ValueRef::Text(bytes) => json!(String::from_utf8_lossy(bytes)),
                _ => Value::Null,
            };
        }
        Ok(object)
    })?;
    data.collect()
}

fn age(task: &Value, now: i64) -> Value {
    let created = task["created_at"].as_i64();
    let started = task["started_at"].as_i64();
    json!({
        "created_age_seconds": created.map(|v| now.saturating_sub(v)),
        "started_age_seconds": started.map(|v| now.saturating_sub(v)),
        "time_to_complete_seconds": task["completed_at"].as_i64().zip(started.or(created))
            .map(|(end, start)| end.saturating_sub(start))
    })
}

pub fn warnings_summary_from_diagnostics(diags: &[Value]) -> Option<Value> {
    if diags.is_empty() {
        return None;
    }
    let levels = ["warning", "error", "critical"];
    let mut kinds = json!({});
    let mut total = 0u64;
    let mut latest = 0i64;
    let mut highest = None;
    for d in diags {
        let kind = d["kind"].as_str()?;
        let n = d["count"].as_u64().unwrap_or(1);
        kinds[kind] = json!(kinds[kind].as_u64().unwrap_or(0).saturating_add(n));
        total = total.saturating_add(n);
        latest = latest.max(d["last_seen_at"].as_i64().unwrap_or(0));
        highest = highest.max(levels.iter().position(|level| d["severity"] == *level));
    }
    Some(json!({"kinds": kinds, "count": total, "latest_at": latest,
        "highest_severity": highest.map(|index| levels[index])}))
}

fn compact_card(task: &Value) -> Value {
    let mut card = json!({});
    for key in [
        "id",
        "title",
        "status",
        "assignee",
        "priority",
        "tenant",
        "created_at",
        "started_at",
        "last_heartbeat_at",
        "block_kind",
        "current_run_started_at",
        "progress",
        "comment_count",
        "warnings",
        "link_counts",
    ] {
        let value = &task[key];
        if key == "link_counts" && value["parents"] == 0 && value["children"] == 0 {
            continue;
        }
        if !value.is_null() && value != "" && value != 0 && value != false {
            card[key] = value.clone();
        }
    }
    let key = if task["latest_summary"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        "latest_summary"
    } else {
        "body"
    };
    let preview: String = task[key]
        .as_str()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(200)
        .collect();
    if !preview.is_empty() {
        card[key] = json!(preview);
    }
    card
}

const TASKS: &str = "SELECT t.*, r.started_at AS current_run_started_at,
    (SELECT summary FROM task_runs s WHERE s.task_id=t.id AND s.summary!=''
     ORDER BY coalesce(s.ended_at,s.started_at) DESC,s.id DESC LIMIT 1) AS latest_summary
    FROM tasks t LEFT JOIN task_runs r ON t.current_run_id=r.id";

#[derive(Default)]
pub struct BoardFilter<'a> {
    pub tenant: Option<&'a str>,
    pub include_archived: bool,
    pub workflow_template_id: Option<&'a str>,
    pub current_step_key: Option<&'a str>,
    pub compact: bool,
}

fn strings(db: &Connection, sql: &str) -> Result<Vec<String>> {
    let mut stmt = db.prepare(sql)?;
    let results = stmt.query_map([], |row| row.get(0))?;
    results.collect()
}

pub fn get_board(db: &Connection, filter: &BoardFilter<'_>, now: i64) -> Result<Value> {
    let tx = db.unchecked_transaction()?;
    let sql = format!(
        "{TASKS} WHERE (?1 IS NULL OR t.tenant=?1)
        AND (?2 OR t.status!='archived') AND (?3 IS NULL OR t.workflow_template_id=?3)
        AND (?4 IS NULL OR t.current_step_key=?4)
        ORDER BY t.priority DESC,t.created_at ASC"
    );
    let tasks = rows(
        &tx,
        &sql,
        params![
            filter.tenant,
            filter.include_archived,
            filter.workflow_template_id,
            filter.current_step_key
        ],
    )?;
    let mut columns = BOARD_COLUMNS.to_vec();
    if filter.include_archived {
        columns.push("archived");
    }
    let mut groups: Vec<Vec<Value>> = vec![Vec::new(); columns.len()];
    let mut counts = tx.prepare(
        "SELECT
        (SELECT count(*) FROM task_links WHERE child_id=?1),
        (SELECT count(*) FROM task_links WHERE parent_id=?1),
        (SELECT count(*) FROM task_comments WHERE task_id=?1),
        (SELECT count(*) FROM task_links l JOIN tasks c ON c.id=l.child_id
         WHERE l.parent_id=?1 AND c.status='done')",
    )?;
    for mut task in tasks {
        let id = task["id"].as_str().ok_or(rusqlite::Error::InvalidQuery)?;
        let (parents, children, comments, done): (i64, i64, i64, i64) =
            counts.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        task["link_counts"] = json!({"parents":parents,"children":children});
        task["comment_count"] = json!(comments);
        task["progress"] = json!((children > 0).then(|| json!({"total":children,"done":done})));
        task["age"] = age(&task, now);
        let index = columns
            .iter()
            .position(|name| task["status"] == *name)
            .unwrap_or(1);
        groups[index].push(task);
    }
    drop(counts);
    let columns: Vec<Value> = columns
        .into_iter()
        .zip(groups)
        .map(|(name, mut tasks)| {
            if name == "done" {
                tasks.sort_by(|a, b| {
                    b["completed_at"]
                        .as_i64()
                        .cmp(&a["completed_at"].as_i64())
                        .then_with(|| b["id"].as_str().cmp(&a["id"].as_str()))
                });
            }
            for task in &mut tasks {
                if filter.compact {
                    *task = compact_card(task);
                } else if let Some(summary) = task["latest_summary"].as_str() {
                    task["latest_summary"] = json!(summary.chars().take(200).collect::<String>());
                }
            }
            json!({"name":name,"tasks":tasks})
        })
        .collect();
    let latest: i64 = tx.query_row("SELECT coalesce(max(id),0) FROM task_events", [], |r| {
        r.get(0)
    })?;
    let tenants = strings(
        &tx,
        "SELECT DISTINCT tenant FROM tasks WHERE tenant IS NOT NULL ORDER BY tenant",
    )?;
    let assignees = strings(
        &tx,
        "SELECT DISTINCT assignee FROM tasks WHERE assignee IS NOT NULL ORDER BY assignee",
    )?;
    tx.commit()?;
    let mut board = json!({"columns":columns,"tenants":tenants,"assignees":assignees,
        "latest_event_id":latest,"now":now});
    if filter.compact {
        board["cards"] = json!("compact");
    }
    Ok(board)
}

pub fn get_task(
    db: &Connection,
    id: &str,
    state_type: Option<&str>,
    state_name: Option<&str>,
    now: i64,
) -> Result<Value> {
    let predicate = match (state_type, state_name) {
        (None, None) => "1",
        (Some("status"), Some(_)) => "status=?2",
        (Some("outcome"), Some(_)) => "outcome=?2",
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let tx = db.unchecked_transaction()?;
    let mut task = rows(&tx, &format!("{TASKS} WHERE t.id=?1"), [id])?
        .pop()
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    task["age"] = age(&task, now);
    let comments = rows(
        &tx,
        "SELECT * FROM task_comments WHERE task_id=? ORDER BY id",
        [id],
    )?;
    let events = rows(
        &tx,
        "SELECT * FROM task_events WHERE task_id=? ORDER BY id",
        [id],
    )?;
    let attachments = rows(
        &tx,
        "SELECT id,task_id,filename,content_type,size,uploaded_by,stored_path,created_at
        FROM task_attachments WHERE task_id=? ORDER BY id",
        [id],
    )?;
    let query =
        format!("SELECT * FROM task_runs WHERE task_id=?1 AND {predicate} ORDER BY started_at,id");
    let runs = match state_name {
        Some(name) => rows(&tx, &query, [id, name])?,
        None => rows(&tx, &query, [id])?,
    };
    let parents = rows(
        &tx,
        "SELECT parent_id FROM task_links WHERE child_id=? ORDER BY parent_id",
        [id],
    )?;
    let children = rows(
        &tx,
        "SELECT child_id FROM task_links WHERE parent_id=? ORDER BY child_id",
        [id],
    )?;
    let links = json!({
        "parents":parents.iter().map(|p| &p["parent_id"]).collect::<Vec<_>>(),
        "children":children.iter().map(|c| &c["child_id"]).collect::<Vec<_>>()
    });
    let link_tasks = rows(&tx, "SELECT id,title,status FROM tasks WHERE id IN (
        SELECT parent_id FROM task_links WHERE child_id=?1 UNION SELECT child_id FROM task_links WHERE parent_id=?1)
        ORDER BY id", [id])?;
    let child_results = rows(
        &tx,
        &format!(
            "SELECT id,title,status,latest_summary,result FROM ({TASKS})
        WHERE id IN (SELECT child_id FROM task_links WHERE parent_id=?1) ORDER BY id"
        ),
        [id],
    )?;
    tx.commit()?;
    Ok(
        json!({"task":task,"comments":comments,"events":events,"attachments":attachments,
        "links":links,"link_tasks":link_tasks,"child_results":child_results,"runs":runs}),
    )
}

pub fn add_comment(
    db: &mut Connection,
    id: &str,
    author: &str,
    body: &str,
    now: i64,
) -> Result<Value> {
    if author.trim().is_empty() || body.trim().is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.query_row("SELECT 1 FROM tasks WHERE id=?", [id], |_| Ok(()))?;
    tx.execute(
        "INSERT INTO task_comments(task_id,author,body,created_at) VALUES(?,?,?,?)",
        params![id, author.trim(), body.trim(), now],
    )?;
    let payload = json!({"author":author,"len":body.chars().count()});
    tx.execute(
        "INSERT INTO task_events(task_id,kind,payload,created_at) VALUES(?,'commented',?,?)",
        params![id, payload.to_string(), now],
    )?;
    tx.commit()?;
    Ok(json!({"ok":true}))
}

pub fn events_after(db: &Connection, cursor: i64) -> Result<Vec<Value>> {
    rows(
        db,
        "SELECT id,task_id,run_id,kind,payload,created_at FROM task_events
        WHERE id>? ORDER BY id ASC LIMIT 200",
        [cursor],
    )
}
