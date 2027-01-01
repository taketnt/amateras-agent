//! Render task handoffs from a single board snapshot. No model or file access.
use super::kanban_db_dispatch::worker_terminal_timeout_env;
use crate::cron::jobs_time::{schedule_wall, utc_iso};
use rusqlite::{types::ValueRef, Connection, Params, Result};
use serde_json::{json, Value};
const DEFAULT_RESULT_SIZE_CHARS: usize = 100_000;
pub(super) fn rows(db: &Connection, sql: &str, args: impl Params) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(sql)?;
    let all = stmt.query_map(args, |r| {
        let mut obj = json!({});
        for (i, name) in r.as_ref().column_names().iter().enumerate() {
            obj[*name] = match r.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(v) => json!(v),
                ValueRef::Text(v) | ValueRef::Blob(v) => json!(String::from_utf8_lossy(v)),
            };
        }
        Ok(obj)
    })?;
    all.collect()
}
pub fn relative_age(ts: i64, now: i64) -> String {
    let delta = now.saturating_sub(ts);
    if delta < 60 {
        "just now".into()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86400 {
        format!("{}h ago", delta / 3600)
    } else {
        format!("{}d ago", delta / 86400)
    }
}
fn stamp(ts: i64, now: i64) -> String {
    let disp = utc_iso(schedule_wall(ts as f64, None).unwrap_or(ts as f64));
    format!(
        "{}, {}",
        disp.get(..16).unwrap_or_default().replace('T', " "),
        relative_age(ts, now)
    )
}
fn strval<'a>(v: &'a Value, k: &str, default: &'a str) -> &'a str {
    v[k].as_str().filter(|s| !s.is_empty()).unwrap_or(default)
}
fn cap(s: &str, id: &str, capped: bool, limit: usize) -> String {
    let s = s.trim();
    if !capped {
        return s.into();
    }
    let n = s.chars().count();
    if n <= limit {
        return s.into();
    }
    format!(
        "{}… [truncated, {} chars omitted; kanban_show(task_id={}) has the full text]",
        s.chars().take(limit).collect::<String>(),
        n - limit,
        json!(id)
    )
}
fn metadata(lines: &mut Vec<String>, v: &Value, id: &str, capped: bool) {
    if let Ok(data) = serde_json::from_str::<Value>(strval(v, "metadata", "")) {
        if data.as_object().is_some_and(|obj| !obj.is_empty()) {
            lines.push(format!(
                "_metadata_: `{}`",
                cap(&data.to_string(), id, capped, 4096)
            ))
        }
    }
}
fn omission(lines: &mut Vec<String>, count: usize, limit: usize, noun: &str) {
    if count > limit {
        let omitted = count - limit;
        let plural = if omitted == 1 { "" } else { "s" };
        lines.push(format!(
            "_({omitted} earlier {noun}{plural} omitted; showing most recent {limit})_"
        ));
    }
}
pub fn render_worker_context(
    db: &Connection,
    id: &str,
    compact: bool,
    now: i64,
    terminal_timeout: Option<&str>,
) -> Result<String> {
    let snapshot = if db.is_autocommit() {
        Some(db.unchecked_transaction()?)
    } else {
        None
    };
    let task = rows(db, "SELECT * FROM tasks WHERE id=?", [id])?
        .pop()
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let assignee = strval(&task, "assignee", "");
    let attachments = rows(
        db,
        "SELECT * FROM task_attachments WHERE task_id=? ORDER BY created_at,id",
        [id],
    )?;
    let attempts=rows(db,"SELECT * FROM (SELECT *,COUNT(*) OVER() AS total FROM task_runs WHERE task_id=? AND ended_at IS NOT NULL ORDER BY started_at DESC,id DESC LIMIT 10) ORDER BY started_at,id",[id])?;
    let parents=rows(db,"SELECT t.id,t.result,t.completed_at,r.ended_at,r.summary,r.metadata FROM task_links l JOIN tasks t ON l.parent_id=t.id LEFT JOIN task_runs r ON r.id=(SELECT id FROM task_runs WHERE task_id=t.id AND outcome='completed' ORDER BY started_at DESC,id ASC LIMIT 1) WHERE l.child_id=?1 AND t.status='done' AND t.tenant IS (SELECT tenant FROM tasks WHERE id=?1) ORDER BY t.id",[id])?;
    let recent = if assignee.is_empty() {
        vec![]
    } else {
        rows(db,"SELECT t.id,t.title,r.summary,r.ended_at FROM task_runs r JOIN tasks t ON t.id=r.task_id WHERE r.profile=?1 AND r.task_id!=?2 AND r.outcome='completed' AND t.tenant IS (SELECT tenant FROM tasks WHERE id=?2) ORDER BY r.ended_at DESC LIMIT 5",[assignee,id])?
    };
    let comments=rows(db,"SELECT * FROM (SELECT *,COUNT(*) OVER() AS total FROM task_comments WHERE task_id=? ORDER BY created_at DESC,id DESC LIMIT 30) ORDER BY created_at,id",[id])?;
    if let Some(tx) = snapshot {
        tx.commit()?
    }
    let render = |capped: bool| {
        let mut l = vec![
            format!("# Kanban task {id}: {}", strval(&task, "title", "")),
            String::new(),
            format!("Assignee: {}", strval(&task, "assignee", "(unassigned)")),
            format!("Status:   {}", strval(&task, "status", "")),
        ];
        if let Some(t) = task["tenant"].as_str().filter(|s| !s.is_empty()) {
            l.push(format!("Tenant:   {t}"))
        }
        l.push(format!(
            "Workspace: {} @ {}",
            strval(&task, "workspace_kind", "scratch"),
            strval(&task, "workspace_path", "(unresolved)")
        ));
        if let Some(n) = task["max_runtime_seconds"].as_i64() {
            l.push(format!("Max runtime: {n}s"));
            if let Some(v) = worker_terminal_timeout_env(Some(n), terminal_timeout)
                .as_deref()
                .or(terminal_timeout)
                .filter(|v| !v.is_empty())
            {
                l.push(format!("Terminal timeout: {v}s"))
            }
        }
        if let Some(b) = task["branch_name"].as_str().filter(|s| !s.is_empty()) {
            l.push(format!("Branch:   {b}"))
        }
        l.push(String::new());
        let body = strval(&task, "body", "");
        if !body.trim().is_empty() {
            l.extend(["## Body".into(), cap(body, id, capped, 8192), String::new()])
        }
        if !attachments.is_empty() {
            l.extend(["## Attachments".into(),"Files attached to this task. Read them with the file/terminal tools at the absolute paths below:".into()]);
            for a in &attachments {
                let n = a["size"].as_u64().unwrap_or(0).div_ceil(1024);
                let size = if n > 0 {
                    format!(", {n} KB")
                } else {
                    String::new()
                };
                let mime = a["content_type"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| format!(", {s}"))
                    .unwrap_or_default();
                l.push(format!(
                    "- `{}`{mime}{size} → `{}`",
                    strval(a, "filename", ""),
                    strval(a, "stored_path", "")
                ));
            }
            l.push(String::new());
        }
        if let Some(first) = attempts.first() {
            let total = first["total"].as_u64().unwrap_or_default() as usize;
            l.push("## Prior attempts on this task".into());
            omission(&mut l, total, 10, "attempt");
            for (i, r) in attempts.iter().enumerate() {
                l.push(format!(
                    "### Attempt {} — {} ({}, {})",
                    total.saturating_sub(attempts.len()) + i + 1,
                    strval(r, "outcome", strval(r, "status", "")),
                    strval(r, "profile", "(unknown)"),
                    stamp(r["started_at"].as_i64().unwrap_or_default(), now)
                ));
                for (k, prefix) in [("summary", ""), ("error", "_error_: ")] {
                    let s = strval(r, k, "");
                    if !s.trim().is_empty() {
                        l.push(format!("{prefix}{}", cap(s, id, capped, 4096)))
                    }
                }
                metadata(&mut l, r, id, capped);
                l.push(String::new());
            }
        }
        if !parents.is_empty() {
            l.extend(["## Parent task results".into(),"_Handoffs from upstream tasks, captured when each parent completed (see age below). These are point-in-time snapshots, not live state — if a result drives your current work and it's not recent, re-verify against the source before acting on it as current._".into()]);
        }
        for t in &parents {
            let p = strval(t, "id", "");
            let age = t["ended_at"]
                .as_i64()
                .or_else(|| t["completed_at"].as_i64())
                .map(|ts| format!(" (completed {})", relative_age(ts, now)))
                .unwrap_or_default();
            l.push(format!("### {p}{age}"));
            let summary = strval(t, "summary", "").trim();
            l.push(cap(
                if summary.is_empty() {
                    strval(t, "result", "(no result recorded)")
                } else {
                    summary
                },
                p,
                capped,
                4096,
            ));
            metadata(&mut l, t, p, capped);
            l.push(String::new());
        }
        if !recent.is_empty() {
            l.push(format!("## Recent work by @{assignee}"));
            for t in &recent {
                let summary = strval(t, "summary", "")
                    .trim()
                    .lines()
                    .next()
                    .unwrap_or("(no summary)")
                    .chars()
                    .take(200)
                    .collect::<String>();
                l.push(format!(
                    "- {} — {} ({}): {summary}",
                    strval(t, "id", ""),
                    strval(t, "title", ""),
                    stamp(t["ended_at"].as_i64().unwrap_or_default(), now)
                ));
            }
            l.push(String::new());
        }
        if let Some(first) = comments.first() {
            l.push("## Comment thread".into());
            omission(
                &mut l,
                first["total"].as_u64().unwrap_or(0) as usize,
                30,
                "comment",
            );
            for c in &comments {
                let author = strval(c, "author", "").replace(['`', '\n', '\r'], "");
                l.push(format!(
                    "comment from worker `{author}` at {}:",
                    stamp(c["created_at"].as_i64().unwrap_or_default(), now)
                ));
                l.push(cap(strval(c, "body", ""), id, capped, 2048));
                l.push(String::new());
            }
        }
        format!("{}\n", l.join("\n").trim_end())
    };
    if !compact {
        let full = render(false);
        if full.chars().count() <= DEFAULT_RESULT_SIZE_CHARS {
            return Ok(full);
        }
    }
    Ok(render(true))
}
#[test]
fn separate_tenants_and_bound_comments() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    super::kanban_db_connect::init_db(&mut db)?;
    db.execute_batch("INSERT INTO tasks(id,title,assignee,status,tenant,created_at) VALUES ('a','task','agent','running','one',0),('b','other','agent','done','two',0);
 INSERT INTO task_runs(task_id,profile,status,outcome,summary,started_at,ended_at) VALUES ('b','agent','done','completed','private','1',2)")?;
    for i in 0..31 {
        super::kanban_db::add_comment(&mut db, "a", "`user`", &format!("note-{i}"), i)?;
    }
    let s = render_worker_context(&db, "a", true, 32, None)?;
    assert!(!s.contains("private"));
    assert!(!s.contains("note-0"));
    assert!(s.contains("note-30"));
    assert!(s.contains("1 earlier comment omitted"));
    assert!(s.contains("worker `user`"));
    Ok(())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_TIMEOUT", InputType::Integer, None)]
};

pub const CTX_MAX_PRIOR_ATTEMPTS: usize = 10;

crate::native::inputs::required! {
    Row {
        ended_at,
        id,
        summary,
        title,
    }
}
