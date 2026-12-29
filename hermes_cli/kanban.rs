//! Board command routing. No implicit worker launch or model calls.
use super::{
    kanban_constants::{sort_order, VALID_STATUSES},
    kanban_db_boards::{normalize_board_slug, Boards},
    kanban_db_connect::{delegated_child, init_db},
    kanban_db_context::rows,
    kanban_output::{fmt_counts, fmt_task_line, task_to_dict},
    kanban_parser::{parse, Parse},
};
use rusqlite::{params_from_iter, Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    env,
    fmt::Write,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

type Output = Result<String, (i32, String)>;

fn err(e: impl ToString) -> (i32, String) {
    (1, e.to_string())
}

fn profile() -> String {
    env::var("AMATERAS_PROFILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "user".into())
}

fn list(db: &Connection, args: &Value) -> Output {
    let mut query = String::from("SELECT * FROM tasks WHERE 1=1");
    let mut params = Vec::new();
    for (key, column) in [
        ("assignee", "assignee"),
        ("status", "status"),
        ("tenant", "tenant"),
        ("session", "session_id"),
        ("workflow_template_id", "workflow_template_id"),
        ("current_step_key", "current_step_key"),
    ] {
        let mut value = args[key].as_str().map(str::to_owned);
        if key == "assignee" && args["mine"] == true && value.as_deref().unwrap_or("").is_empty() {
            value = Some(profile());
        }
        if let Some(v) = value {
            let _ = write!(query, " AND {column} = ?");
            params.push(v);
        }
    }
    if args["archived"] != true && args["status"] != "archived" {
        query.push_str(" AND status != 'archived'");
    }
    query.push_str(" ORDER BY ");
    query.push_str(match args["sort"].as_str() {
        Some(key) => sort_order(key).ok_or_else(|| err("invalid sort order"))?,
        None => "priority DESC, created_at ASC",
    });
    let mut tasks = rows(db, &query, params_from_iter(params)).map_err(err)?;
    if args["json"] == true {
        for task in &mut tasks {
            task["skills"] = task["skills"]
                .as_str()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!([]));
            *task = task_to_dict(task);
        }
        return Ok(json!(tasks).to_string());
    }
    if tasks.is_empty() {
        return Ok("(no matching tasks)".into());
    }
    Ok(tasks.iter().map(fmt_task_line).collect::<Vec<_>>().join("\n"))
}

fn stats(db: &Connection, now: i64, as_json: bool) -> Output {
    let mut status = json!({});
    let mut people = json!({});
    let mut oldest: Option<i64> = None;
    for row in rows(
        db,
        "SELECT status, assignee, COUNT(*) AS n, MIN(created_at) AS ts FROM tasks
         WHERE status != 'archived' GROUP BY status, assignee",
        [],
    )
    .map_err(err)?
    {
        let key = row["status"].as_str().ok_or_else(|| err("missing status"))?;
        status[key] = json!(status[key].as_i64().unwrap_or(0) + row["n"].as_i64().unwrap_or(0));
        if let Some(name) = row["assignee"].as_str() {
            people[name][key] = row["n"].clone();
        }
        if key == "ready" {
            if let Some(ts) = row["ts"].as_i64() {
                oldest = Some(oldest.unwrap_or(ts).min(ts));
            }
        }
    }
    let age = oldest.map(|ts| now.saturating_sub(ts));
    if as_json {
        return Ok(json!({"by_status":status,"by_assignee":people,
            "oldest_ready_age_seconds":age,"now":now}).to_string());
    }
    let mut out = String::from("By status:\n");
    for &key in VALID_STATUSES {
        if key != "archived" {
            let _ = writeln!(out, "  {key:8}  {}", status[key].as_i64().unwrap_or(0));
        }
    }
    if let Some(map) = people.as_object().filter(|m| !m.is_empty()) {
        out.push_str("\nBy assignee:\n");
        for (name, counts) in map {
            let _ = writeln!(out, "  {name:20}  {}", fmt_counts(counts, ""));
        }
    }
    if let Some(n) = age {
        let _ = writeln!(out, "\nOldest ready task age: {n}s");
    }
    Ok(out)
}

fn comment(args: &Value) -> Output {
    let mut body = args["text"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned();
    if let Some(n) = args["max_len"].as_i64() {
        if n < 1 {
            return Err((2, "kanban: --max-len must be positive".into()));
        }
        if body.chars().count() > n as usize {
            let suffix = format!("\n\n[trimmed to {n} chars by --max-len]");
            let keep = (n as usize).saturating_sub(suffix.len());
            body = body.chars().take(keep).collect::<String>().trim_end().to_owned() + &suffix;
        }
    }
    Ok(body)
}

fn subscriptions(db: &Connection, args: &Value) -> Output {
    let subs = super::kanban_db_notify::list_notify_subs(
        db,
        args["task_id"].as_str(),
        &Default::default(),
    )
    .map_err(err)?;
    if args["json"] == true {
        return Ok(json!(subs).to_string());
    }
    if subs.is_empty() {
        return Ok("(no subscriptions)".into());
    }
    let mut out = String::new();
    for s in subs {
        let field = |k: &str| s[k].as_str().unwrap_or_default();
        let _ = write!(out, "  {:10}  {}:{}", field("task_id"), field("platform"), field("chat_id"));
        if !field("thread_id").is_empty() {
            let _ = write!(out, ":{}", field("thread_id"));
        }
        let _ = write!(out, "  (since event {})", s["last_event_id"]);
        for (key, label, default) in [
            ("notifier_profile", "owner", ""),
            ("chat_type", "chat_type", "dm"),
            ("user_id_alt", "user_id_alt", ""),
            ("delivery_mode", "mode", "notify"),
        ] {
            let v = field(key);
            if !v.is_empty() && v != default {
                let _ = write!(out, "  {label}={v}");
            }
        }
        out.push('\n');
    }
    Ok(out)
}

fn expected_run(id: &str) -> Result<Option<i64>, (i32, String)> {
    let Some(task) = env::var_os("AMATERAS_KANBAN_TASK").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if task != id {
        return Err(err(format!("worker is scoped to another task; refusing to mutate {id}")));
    }
    env::var_os("AMATERAS_KANBAN_RUN_ID")
        .filter(|s| !s.is_empty())
        .map(|s| s.to_str().and_then(|v| v.parse().ok()).ok_or_else(|| err("invalid run id")))
        .transpose()
}

fn dispatch(boards: &Boards<'_>, args: &Value, now: i64) -> Output {
    let cmd = args["kanban_action"].as_str().unwrap_or_default();
    if cmd == "boards" {
        return super::kanban_boards::dispatch_boards(boards, args, None);
    }
    let child = boards.delegated_child || delegated_child();
    match cmd {
        "list" | "ls" | "stats" | "context" | "notify-list" | "tail" | "watch" => {}
        _ if child => return Err(err("delegated child cannot mutate Kanban")),
        "init" | "comment" | "heartbeat" | "repair" => boards.check_mutation().map_err(err)?,
        _ => return Err((2, format!("kanban {cmd} is not available in this build"))),
    }
    let board = match args["board"].as_str() {
        Some(raw) => normalize_board_slug(raw).map_err(err)?,
        None => boards.get_current_board(),
    };
    if !boards.board_exists(&board) {
        return Err(err(format!("unknown board: {board}")));
    }
    let path = boards.kanban_db_path(&board).map_err(err)?;
    if path.is_symlink() {
        return Err(err("linked board database"));
    }
    if cmd == "repair" {
        return super::kanban_ops::repair(&path, args);
    }
    let mut db = if child {
        Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?
    } else {
        boards.check_mutation().map_err(err)?;
        std::fs::create_dir_all(boards.home).map_err(err)?;
        let mut db = Connection::open(&path).map_err(err)?;
        init_db(&mut db).map_err(err)?;
        db
    };
    let id = args["task_id"].as_str().unwrap_or_default();
    match cmd {
        "init" => Ok(format!("Kanban DB initialized at {}", path.display())),
        "list" | "ls" => {
            if !child {
                super::kanban_db::recompute_ready(&mut db, now, None).map_err(err)?;
            }
            list(&db, args)
        }
        "stats" => stats(&db, now, args["json"] == true),
        "notify-list" => subscriptions(&db, args),
        "context" => super::kanban_db_context::render_worker_context(&db, id, false, now, None)
            .map_err(err),
        "comment" => {
            let body = comment(args)?;
            let author = args["author"].as_str().filter(|s| !s.is_empty())
                .map(str::to_owned).unwrap_or_else(profile);
            super::kanban_db::add_comment(&mut db, id, &author, &body, now).map_err(err)?;
            Ok(format!("Comment added to {id}"))
        }
        "heartbeat" => {
            if super::kanban_db_dispatch::heartbeat_worker(
                &mut db, id, expected_run(id)?, args["note"].as_str(), now,
            ).map_err(err)? {
                Ok(format!("Heartbeat recorded for {id}"))
            } else {
                Err(err(format!("cannot heartbeat {id} (not running?)")))
            }
        }
        "tail" | "watch" => super::kanban_ops::dispatch_ops(&mut db, cmd, args, None),
        _ => Err(err("unknown action")),
    }
}

pub fn run(words: &[&str]) -> Output {
    let args = match parse(words).map_err(|e| (2, e))? {
        Parse::Help(text) => return Ok(text),
        Parse::Args(args) => args,
    };
    let home = match env::var_os("AMATERAS_KANBAN_HOME").filter(|s| !s.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => crate::amateras_constants::get_amateras_home().map_err(err)?,
    };
    if !home.is_absolute() {
        return Err(err("expected absolute Kanban home"));
    }
    let boards = Boards { home: &home, delegated_child: delegated_child(), current_override: None };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(err)?.as_secs() as i64;
    dispatch(&boards, &args, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_bind_values_and_stats_exclude_archived() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at,assignee) VALUES
            ('a','One','ready',20,'x'), ('b','Two','ready',10,'y'), ('c','Old','archived',1,'x')").unwrap();
        let report: Value = serde_json::from_str(&stats(&db, 60, true).unwrap()).unwrap();
        assert_eq!(report["oldest_ready_age_seconds"], 50);
        assert_eq!(report["by_status"], json!({"ready":2}));
        assert_eq!(report["by_assignee"]["x"], json!({"ready":1}));
        let Parse::Args(args) = parse(&["ls","--assignee","x","--json"]).unwrap() else { panic!() };
        let result: Value = serde_json::from_str(&list(&db, &args).unwrap()).unwrap();
        assert_eq!(result.as_array().unwrap().len(), 1);
        assert_eq!(result[0]["id"], "a");
        assert_eq!(list(&db, &json!({"json":true,"tenant":"' OR 1=1"})).unwrap(), "[]");
    }

    #[test]
    fn reject_child_mutation_before_open() {
        let boards = Boards { home: std::path::Path::new("unused"), delegated_child:true, current_override:None };
        assert!(dispatch(&boards, &json!({"kanban_action":"init"}), 0).unwrap_err().1.contains("delegated"));
        assert_eq!(comment(&json!({"text":["日本","語"]})).unwrap(), "日本 語");
        assert_eq!(comment(&json!({"max_len":0})).unwrap_err().0, 2);
    }
}
