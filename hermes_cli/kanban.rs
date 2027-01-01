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
            params.push(if key == "assignee" {
                v.to_lowercase()
            } else {
                v
            });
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
    Ok(tasks
        .iter()
        .map(fmt_task_line)
        .collect::<Vec<_>>()
        .join("\n"))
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
        let key = row["status"]
            .as_str()
            .ok_or_else(|| err("missing status"))?;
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
            "oldest_ready_age_seconds":age,"now":now})
        .to_string());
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
            body = body
                .chars()
                .take(keep)
                .collect::<String>()
                .trim_end()
                .to_owned()
                + &suffix;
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
        let _ = write!(
            out,
            "  {:10}  {}:{}",
            field("task_id"),
            field("platform"),
            field("chat_id")
        );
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
        return Err(err(format!(
            "worker is scoped to another task; refusing to mutate {id}"
        )));
    }
    env::var_os("AMATERAS_KANBAN_RUN_ID")
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.to_str()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| err("invalid run id"))
        })
        .transpose()
}

fn dispatch(boards: &Boards<'_>, args: &Value, now: i64) -> Output {
    let cmd = args["kanban_action"].as_str().unwrap_or_default();
    let child = boards.delegated_child || delegated_child();
    let scoped = child || env::var_os("AMATERAS_KANBAN_TASK").is_some_and(|s| !s.is_empty());
    if cmd == "boards" {
        if scoped {
            return Err(err("worker cannot access board administration"));
        }
        return super::kanban_boards::dispatch_boards(boards, args, None);
    }
    match cmd {
        "show" | "runs" | "diagnostics" | "diag" | "list" | "ls" | "stats" | "context"
        | "notify-list" | "tail" | "watch" => {}
        _ if child => return Err(err("delegated child cannot mutate Kanban")),
        "block" | "schedule" | "unblock" | "request-review" | "request-changes"
        | "reopen-review" | "claim" | "promote" | "archive" | "complete" | "create" | "assign"
        | "set-model" | "link" | "unlink" | "init" | "comment" | "heartbeat" | "repair" => {
            boards.check_mutation().map_err(err)?
        }
        _ => return Err((2, format!("kanban {cmd} is not available in this build"))),
    }
    let board = match args["board"].as_str() {
        Some(raw) => normalize_board_slug(raw).map_err(err)?,
        None => boards.get_current_board(),
    };
    if scoped && board != boards.get_current_board() {
        return Err(err("worker cannot switch boards"));
    }
    if !boards.board_exists(&board) {
        return Err(err(format!("unknown board: {board}")));
    }
    let path = boards.kanban_db_path(&board).map_err(err)?;
    if scoped {
        if let Some(pin) = env::var_os("AMATERAS_KANBAN_DB").filter(|s| !s.is_empty()) {
            if std::path::Path::new(&pin) != path.as_path() {
                return Err(err("board does not match the worker database"));
            }
        }
    }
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
        "block" | "schedule" | "unblock" => parking(&mut db, cmd, args, now),
        "request-review" | "request-changes" | "reopen-review" => review(&mut db, cmd, args, now),
        "claim" | "promote" | "archive" => lifecycle(&mut db, cmd, args, now),
        "complete" => complete(&mut db, args, now),
        "create" => {
            let mut options = args.clone();
            options["board_meta"] = boards.read_board_metadata(&board).map_err(err)?;
            create(&mut db, &options, now)
        }
        "link" | "unlink" => dependencies(&mut db, cmd, args, now),
        "assign" | "set-model" => assignment(&mut db, cmd, args, now),
        "show" | "runs" | "diagnostics" | "diag" => inspect(&db, cmd, args, now),
        "init" => Ok(format!("Kanban DB initialized at {}", path.display())),
        "list" | "ls" => {
            if !child {
                super::kanban_db::recompute_ready(&mut db, now, None).map_err(err)?;
            }
            list(&db, args)
        }
        "stats" => stats(&db, now, args["json"] == true),
        "notify-list" => subscriptions(&db, args),
        "context" => {
            super::kanban_db_context::render_worker_context(&db, id, false, now, None).map_err(err)
        }
        "comment" => {
            let body = comment(args)?;
            let author = args["author"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(profile);
            super::kanban_db::add_comment(&mut db, id, &author, &body, now).map_err(err)?;
            Ok(format!("Comment added to {id}"))
        }
        "heartbeat" => {
            if super::kanban_db_dispatch::heartbeat_worker(
                &mut db,
                id,
                expected_run(id)?,
                args["note"].as_str(),
                now,
            )
            .map_err(err)?
            {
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
    let boards = Boards {
        home: &home,
        delegated_child: delegated_child(),
        current_override: None,
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(err)?
        .as_secs() as i64;
    dispatch(&boards, &args, now)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_RUN_ID", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
    ]
};

pub fn matches_delegated_child_denied_board_actions(value: &str) -> bool {
    matches!(
        value,
        "create"
            | "new"
            | "rm"
            | "remove"
            | "delete"
            | "switch"
            | "use"
            | "rename"
            | "set-default-workdir"
            | "import"
    )
}

pub fn matches_delegated_child_denied_actions(value: &str) -> bool {
    matches!(
        value,
        "init"
            | "create"
            | "swarm"
            | "assign"
            | "reclaim"
            | "reassign"
            | "link"
            | "unlink"
            | "claim"
            | "comment"
            | "attach"
            | "attach-rm"
            | "complete"
            | "edit"
            | "block"
            | "schedule"
            | "unblock"
            | "promote"
            | "archive"
            | "dispatch"
            | "daemon"
            | "repair"
            | "heartbeat"
            | "notify-subscribe"
            | "notify-unsubscribe"
            | "specify"
            | "decompose"
            | "request-review"
            | "request-changes"
            | "reopen-review"
            | "gc"
    )
}

crate::native::inputs::required! {
    Entry {
        counts,
        name,
        on_disk,
    }
    Row {
        task_id,
    }
    Stats {
        by_assignee,
        by_status,
        oldest_ready_age_seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_bind_values_and_stats_exclude_archived() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        db.execute_batch(
            "INSERT INTO tasks(id,title,status,created_at,assignee) VALUES
            ('a','One','ready',20,'x'), ('b','Two','ready',10,'y'), ('c','Old','archived',1,'x')",
        )
        .unwrap();
        let report: Value = serde_json::from_str(&stats(&db, 60, true).unwrap()).unwrap();
        assert_eq!(report["oldest_ready_age_seconds"], 50);
        assert_eq!(report["by_status"], json!({"ready":2}));
        assert_eq!(report["by_assignee"]["x"], json!({"ready":1}));
        let Parse::Args(args) = parse(&["ls", "--assignee", "x", "--json"]).unwrap() else {
            panic!()
        };
        let result: Value = serde_json::from_str(&list(&db, &args).unwrap()).unwrap();
        assert_eq!(result.as_array().unwrap().len(), 1);
        assert_eq!(result[0]["id"], "a");
        assert_eq!(
            list(&db, &json!({"json":true,"tenant":"' OR 1=1"})).unwrap(),
            "[]"
        );
    }

    #[test]
    fn reject_child_mutation_before_open() {
        let boards = Boards {
            home: std::path::Path::new("unused"),
            delegated_child: true,
            current_override: None,
        };
        assert!(dispatch(&boards, &json!({"kanban_action":"init"}), 0)
            .unwrap_err()
            .1
            .contains("delegated"));
        assert_eq!(comment(&json!({"text":["日本","語"]})).unwrap(), "日本 語");
        assert_eq!(comment(&json!({"max_len":0})).unwrap_err().0, 2);
    }
}

fn create_option_error(message: impl std::fmt::Display) -> (i32, String) {
    (2, format!("kanban: {message}"))
}

fn create_duration(value: Option<&str>) -> Result<Option<i64>, (i32, String)> {
    let Some(raw) = value.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let s = raw.trim();
    if let Ok(seconds) = s.parse::<i64>() {
        return Ok(Some(seconds));
    }
    let malformed = || {
        create_option_error(format!(
            "--max-runtime: malformed duration {raw:?} (expected 30s, 5m, 2h, 1d, or a number)"
        ))
    };
    let factor = match s.as_bytes().last().map(u8::to_ascii_lowercase) {
        Some(b's') => 1.0,
        Some(b'm') => 60.0,
        Some(b'h') => 3600.0,
        Some(b'd') => 86400.0,
        _ => return Err(malformed()),
    };
    let seconds = s[..s.len() - 1]
        .trim()
        .parse::<f64>()
        .map_err(|_| malformed())?
        * factor;
    if !seconds.is_finite() || seconds < i64::MIN as f64 || seconds >= -(i64::MIN as f64) {
        return Err(malformed());
    }
    Ok(Some(seconds as i64))
}

type WorkspaceSelection<'a> = (Option<&'a str>, Option<String>);

fn create_workspace(raw: Option<&str>) -> Result<WorkspaceSelection<'_>, (i32, String)> {
    let Some(value) = raw.filter(|s| !s.is_empty()) else {
        return Ok((None, None));
    };
    let workspace = value.trim();
    if matches!(workspace, "scratch" | "worktree") {
        return Ok((Some(workspace), None));
    }
    for kind in ["dir", "worktree"] {
        if let Some(rest) = workspace
            .strip_prefix(kind)
            .and_then(|s| s.strip_prefix(':'))
        {
            let path = rest.trim();
            if path.is_empty() {
                return Err(create_option_error(format!(
                    "--workspace {kind}: requires a path after the colon"
                )));
            }
            let path = if path == "~" || path.starts_with("~/") {
                let home = env::var("HOME")
                    .or_else(|_| env::var("USERPROFILE"))
                    .map_err(|_| {
                        create_option_error("--workspace cannot resolve home directory")
                    })?;
                format!("{}{}", home.trim_end_matches('/'), &path[1..])
            } else {
                path.to_owned()
            };
            return Ok((Some(kind), Some(path)));
        }
    }
    Err(create_option_error(format!(
        "unknown --workspace value {value:?}: use scratch, worktree, worktree:<path>, or dir:<path>"
    )))
}

fn create_input(
    args: &Value,
    read_body: impl FnOnce(&str) -> std::io::Result<String>,
) -> Result<Value, (i32, String)> {
    let mut body = args["body"].clone();
    if let Some(file) = args["body_file"].as_str() {
        if !body.is_null() {
            return Err(create_option_error(
                "--body and --body-file are mutually exclusive",
            ));
        }
        let text = read_body(file).map_err(|e| create_option_error(format!("--body-file: {e}")))?;
        let text = if file == "-" {
            &text
        } else {
            text.strip_prefix('\u{feff}').unwrap_or(&text)
        };
        body = json!(text.replace("\r\n", "\n").replace('\r', "\n"));
    }
    let (kind, path) = create_workspace(args["workspace"].as_str())?;
    let branch = args["branch"].as_str().map(str::trim);
    if let Some(name) = branch {
        if name.is_empty() {
            return Err(create_option_error("--branch requires a non-empty name"));
        }
        if name.starts_with('-') {
            return Err(create_option_error("--branch must not start with '-'"));
        }
        if name.chars().any(char::is_whitespace) {
            return Err(create_option_error("--branch must not contain whitespace"));
        }
        if kind != Some("worktree") {
            return Err(create_option_error(
                "--branch is only valid with --workspace worktree",
            ));
        }
    }
    let runtime = create_duration(args["max_runtime"].as_str())?;
    if let Some(n) = args["max_retries"].as_i64().filter(|v| *v < 1) {
        return Err(create_option_error(format!(
            "--max-retries must be >= 1 (got {n}); use 1 to trip on the first failure."
        )));
    }
    let author = args["created_by"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(profile);
    let creator = if delegated_child() {
        None
    } else {
        env::var("AMATERAS_KANBAN_TASK").ok()
    };
    let mut input = json!({
        "title": args["title"], "body": body, "assignee": args["assignee"],
        "created_by": author, "workspace_kind": kind, "workspace_path": path, "branch_name": branch,
        "project_id": args["project"], "tenant": args["tenant"],
        "priority": args["priority"].as_i64().unwrap_or(0),
        "parents": args["parent"].as_array().cloned().unwrap_or_default(),
        "triage": args["triage"] == true, "idempotency_key": args["idempotency_key"],
        "max_runtime_seconds": runtime,
        "skills": args["skills"].as_array().filter(|a| !a.is_empty()),
        "max_retries": args["max_retries"], "model_override": args["model_override"],
        "provider_override": args["provider_override"], "goal_mode": args["goal_mode"] == true,
        "goal_max_turns": args["goal_max_turns"], "completion_contract": args["completion_contract"],
        "initial_status": args["initial_status"].as_str().unwrap_or("running"),
        "creator_task_id": creator
    });
    input["board_meta"] = args["board_meta"].clone();
    for key in [
        "reasoning_effort",
        "session_id",
        "board",
        "project_source_task_id",
    ] {
        input[key] = Value::Null;
    }
    Ok(input)
}

fn create(db: &mut Connection, args: &Value, now: i64) -> Output {
    super::kanban_db_connect::check_write(db).map_err(err)?;
    let input = create_input(args, |file| {
        if file == "-" {
            std::io::read_to_string(std::io::stdin().lock())
        } else {
            std::fs::read_to_string(file)
        }
    })?;
    let id = super::kanban_db::create_task(db, &input, now).map_err(err)?;
    let mut task = rows(db, "SELECT * FROM tasks WHERE id=?", [&id])
        .map_err(err)?
        .pop()
        .ok_or_else(|| err(format!("created task {id} could not be read")))?;
    if args["json"] == true {
        task["skills"] = task["skills"]
            .as_str()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!([]));
        return Ok(task_to_dict(&task).to_string());
    }
    let status = task["status"].as_str().unwrap_or_default();
    let assignee = task["assignee"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("-");
    Ok(format!("Created {id}  ({status}, assignee={assignee})"))
}

#[cfg(test)]
mod create_tests {
    use super::*;

    fn options(words: &[&str]) -> Value {
        let Parse::Args(args) = parse(words).unwrap() else {
            panic!()
        };
        args
    }

    #[test]
    fn convert_create_flags_and_body() {
        let args = options(&[
            "create",
            "仕事",
            "--body-file",
            "description",
            "--workspace",
            "worktree: /repo",
            "--branch",
            " fix ",
            "--parent",
            "a",
            "--parent",
            "b",
            "--max-runtime",
            "1.25H",
            "--skill",
            "test",
            "--goal",
            "--goal-max-turns",
            "4",
            "--max-retries",
            "1",
        ]);
        let data = create_input(&args, |file| {
            assert_eq!(file, "description");
            Ok("\u{feff}本文\r\n".into())
        })
        .unwrap();
        assert_eq!(data["body"], "本文\n");
        assert_eq!(data["branch_name"], "fix");
        assert_eq!(data["workspace_path"], "/repo");
        assert_eq!(data["max_runtime_seconds"], 4500);
        assert_eq!(data["parents"], json!(["a", "b"]));
        assert_eq!(data["skills"], json!(["test"]));
        assert_eq!(data["goal_max_turns"], 4);
        let data = create_input(&options(&["create", "task"]), |_| panic!()).unwrap();
        assert!(data["workspace_kind"].is_null() && data["skills"].is_null());
        assert_eq!(data["initial_status"], "running");
        assert_eq!(
            create_workspace(Some("scratch")).unwrap(),
            (Some("scratch"), None)
        );
    }

    #[test]
    fn reject_invalid_create_flags_before_db_write() {
        for args in [
            json!({"body":"","body_file":"-"}),
            json!({"workspace":"dir: "}),
            json!({"workspace":"scratch","branch":"fix"}),
            json!({"workspace":"worktree","branch":"-x"}),
            json!({"workspace":"worktree","branch":"a b"}),
            json!({"max_retries":0}),
            json!({"max_runtime":"NaNm"}),
            json!({"max_runtime":"5y"}),
        ] {
            assert_eq!(create_input(&args, |_| panic!()).unwrap_err().0, 2);
        }
        assert_eq!(create_duration(Some("20")).unwrap(), Some(20));
        assert_eq!(create_duration(Some("0.5d")).unwrap(), Some(43200));
        assert_eq!(
            create_input(&json!({"body_file":"-"}), |_| Ok("in".into())).unwrap()["body"],
            "in"
        );
    }
}

fn inspect_text<'a>(v: &'a Value, key: &str, default: &'a str) -> &'a str {
    v[key].as_str().filter(|s| !s.is_empty()).unwrap_or(default)
}
fn inspect_decode(v: &mut Value, key: &str) {
    if let Some(raw) = v[key].as_str() {
        v[key] = serde_json::from_str(raw).unwrap_or_default();
    }
}
fn inspect_stamp(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().map(|x| x as i64))
        .or_else(|| {
            let raw = v.as_str()?.trim();
            raw.parse()
                .ok()
                .or_else(|| super::kanban_db_schedule::parse_until_iso(raw))
        })
}
fn inspect_diags(
    out: &mut String,
    items: &[super::kanban_diagnostics::Diagnostic],
    with_kind: bool,
) {
    fn scalar(v: &Value) -> String {
        if v.is_null() {
            "None".into()
        } else {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        }
    }
    for d in items {
        let icon = match d.severity {
            "warning" => "⚠",
            "error" => "!!",
            "critical" => "!!!",
            _ => "?",
        };
        let prefix = if with_kind {
            format!("{}: ", d.kind)
        } else {
            String::new()
        };
        let _ = writeln!(out, "    {icon} [{}] {prefix}{}", d.severity, d.title);
        if let Some(data) = d.data.as_object().filter(|m| !m.is_empty()) {
            let bits = data
                .iter()
                .map(|(k, v)| {
                    let val = if let Some(a) = v.as_array() {
                        a.iter().map(scalar).collect::<Vec<_>>().join(",")
                    } else {
                        scalar(v)
                    };
                    format!("{k}={val}")
                })
                .collect::<Vec<_>>();
            let _ = writeln!(out, "       data: {}", bits.join(" | "));
        }
        for a in d.actions.iter().filter(|a| a.suggested) {
            let _ = writeln!(out, "       → {}", a.label);
        }
    }
}
fn inspect_allowlist(cfg: &Value) -> String {
    const CLOSED:&str="none (fail-closed: kanban.dispatch_profiles is present but names no valid profile, or the config could not be read — omit the key to allow any)";
    let k = &cfg["kanban"];
    if (!cfg.is_null() && !cfg.is_object()) || (!k.is_null() && !k.is_object()) {
        return CLOSED.into();
    }
    let Some(raw) = k.get("dispatch_profiles") else {
        return "any".into();
    };
    let names: Vec<_> = if let Some(a) = raw.as_array() {
        a.iter().filter_map(Value::as_str).collect()
    } else {
        raw.as_str().unwrap_or_default().split(',').collect()
    };
    let sorted: std::collections::BTreeSet<_> = names
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect();
    if sorted.is_empty() {
        CLOSED.into()
    } else {
        sorted.into_iter().collect::<Vec<_>>().join(", ")
    }
}
fn inspect_board(db: &Connection, args: &Value, now: i64) -> Output {
    use super::kanban_diagnostics as kd;
    use std::collections::HashMap;
    let target = args["task"].as_str().filter(|s| !s.is_empty());
    let floor = args["severity"].as_str().filter(|s| !s.is_empty());
    if floor.is_some_and(|x| !kd::SEVERITY_ORDER.contains(&x)) {
        return Err((2, "unknown severity".into()));
    }
    let tasks = rows(
        db,
        "SELECT * FROM tasks WHERE (?1 IS NULL AND status!='archived') OR id=?1",
        [target],
    )
    .map_err(err)?;
    if let Some(id) = target {
        if tasks.is_empty() {
            return Err(err(format!("no such task: {id}")));
        }
    }
    let mut events: HashMap<String, Vec<Value>> = HashMap::new();
    let mut runs: HashMap<String, Vec<Value>> = HashMap::new();
    let mut graph: HashMap<String, Value> = HashMap::new();
    if !tasks.is_empty() {
        for (table, group, order) in [
            ("task_events", &mut events, "created_at,id"),
            ("task_runs", &mut runs, "started_at,id"),
        ] {
            let order = if target.is_some() { order } else { "id" };
            let sql=format!("SELECT * FROM {table} WHERE task_id IN (SELECT id FROM tasks WHERE (?1 IS NULL AND status!='archived') OR id=?1) ORDER BY {order}");
            for row in rows(db, &sql, [target]).map_err(err)? {
                let id = inspect_text(&row, "task_id", "").to_owned();
                group.entry(id).or_default().push(row);
            }
        }
        for (key, own, other) in [
            ("children", "parent_id", "child_id"),
            ("parents", "child_id", "parent_id"),
        ] {
            let sql=format!("SELECT l.{own} AS owner_id,t.id,t.title,t.status FROM task_links l JOIN tasks t ON t.id=l.{other}
                WHERE (?1 IS NULL OR l.{own}=?1) ORDER BY l.{own},t.id");
            for row in rows(db, &sql, [target]).map_err(err)? {
                let bucket = graph
                    .entry(inspect_text(&row, "owner_id", "").to_owned())
                    .or_insert_with(|| json!({"parents":[],"children":[]}));
                if let Some(a) = bucket[key].as_array_mut() {
                    a.push(row);
                }
            }
        }
    }
    let cfg = kd::config_from_runtime_config(&args["runtime_config"]);
    let allow = inspect_allowlist(&args["runtime_config"]);
    let mut report = Vec::new();
    let mut text = String::new();
    let mut total = 0;
    for t in tasks {
        let id = inspect_text(&t, "id", "");
        let mut ds = kd::compute_task_diagnostics(
            &t,
            events.get(id).map(Vec::as_slice).unwrap_or(&[]),
            runs.get(id).map(Vec::as_slice).unwrap_or(&[]),
            Some(now),
            Some(&cfg),
            graph.get(id),
        );
        ds.retain(|d| kd::severity_at_or_above(Some(d.severity), floor));
        if ds.is_empty() && (target.is_none() || floor.is_some()) {
            continue;
        }
        total += ds.len();
        let _ = writeln!(
            text,
            "  {id}  {:8}  @{:18}  {}",
            inspect_text(&t, "status", "?"),
            inspect_text(&t, "assignee", "(unassigned)"),
            inspect_text(&t, "title", "(untitled)")
        );
        inspect_diags(&mut text, &ds, true);
        text.push('\n');
        report.push(json!({"task_id":id,"title":t["title"],"status":t["status"],"assignee":t["assignee"],"diagnostics":ds.iter().map(kd::Diagnostic::to_dict).collect::<Vec<_>>()}));
    }
    if args["json"] == true {
        report.push(json!({"task_id":null,"dispatch_profiles":allow,"diagnostics":[]}));
        return Ok(Value::Array(report).to_string());
    }
    let heading = format!("kanban.dispatch_profiles: {allow}\n");
    if report.is_empty() {
        return Ok(heading + "No active diagnostics on this board.");
    }
    Ok(format!(
        "{heading}{total} active diagnostic(s) across {} task(s):\n\n{text}",
        report.len()
    ))
}
fn inspect_run_lines(id: &str, runs: &[Value], now: i64, show: bool) -> String {
    use super::kanban_output::fmt_ts;
    if runs.is_empty() {
        return if show {
            String::new()
        } else {
            format!("(no runs yet for {id})")
        };
    }
    let mut out = if show {
        format!("\nRuns ({}):\n", runs.len())
    } else {
        format!(
            "{:3}  {:12}  {:16}  {:>8}  STARTED\n",
            "#", "OUTCOME", "PROFILE", "ELAPSED"
        )
    };
    for (index, r) in runs.iter().enumerate() {
        let start = inspect_stamp(&r["started_at"]).unwrap_or_default();
        let end = inspect_stamp(&r["ended_at"]).filter(|n| *n != 0);
        let elapsed = end.unwrap_or(now).saturating_sub(start).max(0);
        let profile = inspect_text(r, "profile", "-");
        let status = inspect_text(r, "status", "active");
        let outcome = inspect_text(
            r,
            "outcome",
            if !show && end.is_none() {
                "(running)"
            } else {
                status
            },
        );
        let when = fmt_ts(Some(start));
        if show {
            let el = if end.is_some() {
                format!("{elapsed}s")
            } else {
                "active".into()
            };
            let _ = writeln!(
                out,
                "  #{:<3} {outcome:<12} @{profile}  {el}  {when}",
                r["id"].as_i64().unwrap_or_default()
            );
        } else {
            let el = if elapsed < 60 {
                format!("{elapsed}s")
            } else if elapsed < 3600 {
                format!("{}m", elapsed / 60)
            } else {
                format!("{:.1}h", elapsed as f64 / 3600.)
            };
            let _ = writeln!(
                out,
                "{:3}  {outcome:12}  {profile:16}  {el:>8}  {when}",
                index + 1
            );
        }
        for (field, mark) in [("summary", "→"), ("error", if show { "!" } else { "✖" })] {
            let value = inspect_text(r, field, "");
            if value.is_empty() {
                continue;
            }
            let v = if show || field == "summary" {
                value.lines().next().unwrap_or("")
            } else {
                value
            };
            let clipped: String = v.chars().take(if show { 160 } else { 100 }).collect();
            let pad = if show { "        " } else { "     " };
            let _ = writeln!(out, "{pad}{mark} {clipped}");
        }
    }
    out
}

fn inspect(db: &Connection, cmd: &str, args: &Value, now: i64) -> Output {
    use super::kanban_output::{fmt_ts, obj_dict, RUNS_RUN_FIELDS, SHOW_RUN_FIELDS};
    if matches!(cmd, "diagnostics" | "diag") {
        return inspect_board(db, args, now);
    }
    if !matches!(cmd, "show" | "runs") {
        return Err((2, "unknown inspection command".into()));
    }
    let id = inspect_text(args, "task_id", "");
    let kind = args["state_type"].as_str();
    let state = args["state_name"].as_str();
    if kind.is_some() != state.is_some() {
        return Err((
            2,
            format!("kanban {cmd}: pass both --state-type and --state-name, or omit both"),
        ));
    }
    if !matches!(kind, None | Some("status" | "outcome")) {
        return Err((2, "state_type must be 'status' or 'outcome'".into()));
    }
    let mut runs=rows(db,"SELECT * FROM task_runs WHERE task_id=?1 AND (?2 IS NULL OR (?2='status' AND status=?3) OR (?2='outcome' AND outcome=?3)) ORDER BY started_at,id",
        rusqlite::params![id,kind,state]).map_err(err)?;
    for r in &mut runs {
        inspect_decode(r, "metadata");
        r["started_at"] = json!(inspect_stamp(&r["started_at"]).unwrap_or_default());
        r["ended_at"] = json!(inspect_stamp(&r["ended_at"]));
        *r = obj_dict(
            r,
            if cmd == "runs" {
                RUNS_RUN_FIELDS
            } else {
                SHOW_RUN_FIELDS
            },
        );
    }
    if cmd == "runs" {
        return Ok(if args["json"] == true {
            Value::Array(runs).to_string()
        } else {
            inspect_run_lines(id, &runs, now, false)
        });
    }
    let mut t = rows(db, "SELECT * FROM tasks WHERE id=?", [id])
        .map_err(err)?
        .pop()
        .ok_or_else(|| err(format!("no such task: {id}")))?;
    for key in ["skills", "completion_contract"] {
        inspect_decode(&mut t, key);
    }
    for key in [
        "started_at",
        "completed_at",
        "created_at",
        "scheduled_until",
    ] {
        t[key] = json!(inspect_stamp(&t[key]));
    }
    let mut events=rows(db,"SELECT kind,payload,created_at,run_id FROM task_events WHERE task_id=? ORDER BY created_at,id",[id]).map_err(err)?;
    for e in &mut events {
        inspect_decode(e, "payload");
        e["created_at"] = json!(inspect_stamp(&e["created_at"]).unwrap_or_default());
    }
    let mut comments = rows(
        db,
        "SELECT author,body,created_at FROM task_comments WHERE task_id=? ORDER BY created_at,id",
        [id],
    )
    .map_err(err)?;
    for c in &mut comments {
        c["created_at"] = json!(inspect_stamp(&c["created_at"]).unwrap_or_default());
    }
    let summary=rows(db,"SELECT summary FROM task_runs WHERE task_id=? AND summary IS NOT NULL AND summary!='' ORDER BY COALESCE(ended_at,started_at) DESC,id DESC LIMIT 1",[id])
        .map_err(err)?.pop().map(|r|r["summary"].clone()).unwrap_or_default();
    let mut graph = json!({});
    let mut links = json!({});
    for (key, own, other) in [
        ("parents", "child_id", "parent_id"),
        ("children", "parent_id", "child_id"),
    ] {
        let query=format!("SELECT l.{other} AS id,t.title,t.status FROM task_links l LEFT JOIN tasks t ON t.id=l.{other} WHERE l.{own}=? ORDER BY l.{other}");
        let mut related = rows(db, &query, [id]).map_err(err)?;
        links[key] = json!(related.iter().map(|v| &v["id"]).collect::<Vec<_>>());
        related.retain(|v| !v["status"].is_null());
        graph[key] = Value::Array(related);
    }
    if args["json"] == true {
        return Ok(json!({"task":task_to_dict(&t),"latest_summary":summary,"parents":links["parents"],"children":links["children"],
            "comments":comments,"events":events,"runs":runs}).to_string());
    }
    fn field(out: &mut String, key: &str, value: &str) {
        let _ = writeln!(out, "  {:<11}{value}", format!("{key}:"));
    }
    fn joined(value: &Value) -> String {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }
    let mut out = format!("Task {id}: {}\n", inspect_text(&t, "title", ""));
    field(&mut out, "status", inspect_text(&t, "status", ""));
    field(&mut out, "assignee", inspect_text(&t, "assignee", "-"));
    let f = |k: &str| inspect_text(&t, k, "");
    if !f("tenant").is_empty() {
        field(&mut out, "tenant", f("tenant"));
    }
    let mut ws = f("workspace_kind").to_owned();
    if !f("workspace_path").is_empty() {
        let _ = write!(ws, " @ {}", f("workspace_path"));
    }
    field(&mut out, "workspace", &ws);
    if !f("branch_name").is_empty() {
        field(&mut out, "branch", f("branch_name"));
    }
    let skills = joined(&t["skills"]);
    if !skills.is_empty() {
        field(&mut out, "skills", &skills);
    }
    if !f("model_override").is_empty() {
        let mut m = f("model_override").to_owned();
        if !f("provider_override").is_empty() {
            let _ = write!(m, " (provider: {})", f("provider_override"));
        }
        field(&mut out, "model", &m);
    }
    let default = super::kanban_constants::DEFAULT_FAILURE_LIMIT;
    let (limit, source) = if let Some(n) = t["max_retries"].as_i64() {
        (n, "task")
    } else if let Some(n) = args["runtime_config"]["kanban"]["failure_limit"]
        .as_i64()
        .filter(|n| *n != default)
    {
        (n, "config kanban.failure_limit")
    } else {
        (default, "default")
    };
    let _ = writeln!(out, "  max-retries: {limit} ({source})");
    field(
        &mut out,
        "created",
        &format!(
            "{} by {}",
            fmt_ts(t["created_at"].as_i64()),
            inspect_text(&t, "created_by", "-")
        ),
    );
    let ds = super::kanban_diagnostics::compute_task_diagnostics(
        &t,
        &events,
        &runs,
        Some(now),
        None,
        Some(&graph),
    );
    if !ds.is_empty() {
        let _ = writeln!(out, "\n  Diagnostics ({}):", ds.len());
        inspect_diags(&mut out, &ds, false);
    }
    for (label, key) in [("started", "started_at"), ("completed", "completed_at")] {
        if let Some(n) = t[key].as_i64().filter(|n| *n != 0) {
            field(&mut out, label, &fmt_ts(Some(n)));
        }
    }
    for key in ["parents", "children"] {
        let ids = joined(&links[key]);
        if !ids.is_empty() {
            field(&mut out, key, &ids);
        }
    }
    if !f("body").is_empty() {
        let _ = writeln!(out, "\nBody:\n{}", f("body"));
    }
    if !f("result").is_empty() {
        let _ = writeln!(out, "\nResult:\n{}", f("result"));
    } else if let Some(body) = summary.as_str() {
        let _ = writeln!(out, "\nLatest summary:\n{body}");
    }
    if !comments.is_empty() {
        let _ = writeln!(out, "\nComments ({}):", comments.len());
        for c in &comments {
            let _ = writeln!(
                out,
                "  [{}] {}: {}",
                fmt_ts(c["created_at"].as_i64()),
                inspect_text(c, "author", ""),
                inspect_text(c, "body", "")
            );
        }
    }
    if !events.is_empty() {
        let _ = writeln!(out, "\nEvents ({}):", events.len());
        for e in events.iter().skip(events.len().saturating_sub(20)) {
            let _ = write!(out, "  [{}]", fmt_ts(e["created_at"].as_i64()));
            if let Some(n) = e["run_id"].as_i64().filter(|n| *n != 0) {
                let _ = write!(out, " [run {n}]");
            }
            let _ = write!(out, " {}", inspect_text(e, "kind", ""));
            if !e["payload"].is_null() && e["payload"] != json!({}) {
                let _ = write!(out, " {}", e["payload"]);
            }
            out.push('\n');
        }
    }
    out.push_str(&inspect_run_lines(id, &runs, now, true));
    Ok(out)
}

#[cfg(test)]
mod inspect_tests {
    use super::*;
    #[test]
    fn history_filters_keep_independent_handoff() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)
            .unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at,claim_lock,skills) VALUES('a','A','ready',1,'private','[\"write\"]'),('b','B','done',2,NULL,NULL);
            INSERT INTO task_links VALUES('b','a');
            INSERT INTO task_runs(task_id,status,started_at,ended_at,summary,metadata) VALUES('a','failed',30,20,'prior','{\"items\":2}'),('a','running',40,NULL,'newest',NULL);").unwrap();
        let mut args = json!({"task_id":"a","json":true,"state_type":"status"});
        assert_eq!(inspect(&db, "show", &args, 60).unwrap_err().0, 2);
        args["state_name"] = json!("failed");
        let v: Value = serde_json::from_str(&inspect(&db, "show", &args, 60).unwrap()).unwrap();
        assert_eq!(v["latest_summary"], "newest");
        assert_eq!(v["runs"].as_array().unwrap().len(), 1);
        assert_eq!(v["runs"][0]["metadata"]["items"], 2);
        assert_eq!(v["parents"], json!(["b"]));
        assert_eq!(v["task"]["skills"], json!(["write"]));
        assert!(v["task"].get("claim_lock").is_none());
        args["json"] = json!(false);
        assert!(inspect(&db, "runs", &args, 60).unwrap().contains(" 0s "));
        assert!(inspect(&db, "show", &args, 60)
            .unwrap()
            .contains("Latest summary:\nnewest"));
    }
    #[test]
    fn scoped_board_diagnostics() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)
            .unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at,consecutive_failures) VALUES('a','x','blocked',0,2),('b','y','archived',0,3)").unwrap();
        let mut args =
            json!({"json":true,"runtime_config":{"kanban":{"dispatch_profiles":["Z","a","a"]}}});
        let v: Value = serde_json::from_str(&inspect(&db, "diag", &args, 10).unwrap()).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2);
        assert_eq!(v[0]["diagnostics"][0]["kind"], "repeated_failures");
        assert_eq!(v[1]["dispatch_profiles"], "a, z");
        assert!(v[1]["task_id"].is_null());
        args["severity"] = json!("critical");
        let v: Value =
            serde_json::from_str(&inspect(&db, "diagnostics", &args, 10).unwrap()).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 1);
        args["task"] = json!("not_found");
        assert_eq!(inspect(&db, "diag", &args, 10).unwrap_err().0, 1);
    }
}

fn dependencies(db: &mut Connection, cmd: &str, args: &Value, now: i64) -> Output {
    let parent = args["parent_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| (2, "parent_id is required".to_owned()))?;
    let child = args["child_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| (2, "child_id is required".to_owned()))?;
    match cmd {
        "link" => {
            // Ownership proof applies only when linking this worker's own card.
            // Foreign running children must never receive the caller's run ID.
            let expected = if env::var("AMATERAS_KANBAN_TASK").ok().as_deref() == Some(child) {
                env::var("AMATERAS_KANBAN_RUN_ID")
                    .ok()
                    .and_then(|s| s.trim().parse::<i64>().ok())
            } else {
                None
            };
            let gated =
                super::kanban_db::link_tasks(db, parent, child, expected, now).map_err(err)?;
            let mut message = format!("Linked {parent} -> {child}");
            if gated {
                let _=write!(message,"\nNote: {child} was ready and is now todo — parent {parent} is not done yet. The ready -> running claim re-checks parents, so the child only runs after the parent completes; use \x60amateras kanban unlink {parent} {child}\x60 to run it now.");
            }
            Ok(message)
        }
        "unlink" => {
            if super::kanban_db::unlink_tasks(db, parent, child, now).map_err(err)? {
                Ok(format!("Unlinked {parent} -> {child}"))
            } else {
                Err(err(format!("No such link: {parent} -> {child}")))
            }
        }
        _ => Err((2, format!("unknown dependency action: {cmd}"))),
    }
}

#[cfg(test)]
mod dependency_cli_tests {
    use super::*;
    #[test]
    fn parse_link_and_unlink_and_report_gate() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at) VALUES('p','parent','ready',1),('c','child','ready',1)").unwrap();
        let Parse::Args(args) = parse(&["link", "p", "c"]).unwrap() else {
            panic!()
        };
        let message = dependencies(&mut db, "link", &args, 2).unwrap();
        assert!(message.starts_with("Linked p -> c\nNote: c was ready and is now todo"));
        assert!(message.contains("amateras kanban unlink p c"));
        assert_eq!(
            dependencies(&mut db, "link", &args, 3).unwrap(),
            "Linked p -> c"
        );
        let Parse::Args(args) = parse(&["unlink", "p", "c"]).unwrap() else {
            panic!()
        };
        assert_eq!(
            dependencies(&mut db, "unlink", &args, 4).unwrap(),
            "Unlinked p -> c"
        );
        assert_eq!(
            dependencies(&mut db, "unlink", &args, 5).unwrap_err(),
            (1, "No such link: p -> c".to_owned())
        );
        assert_eq!(
            dependencies(&mut db, "link", &json!({"child_id":"c"}), 6)
                .unwrap_err()
                .0,
            2
        );
    }
}

fn assignment(db: &mut Connection, cmd: &str, args: &Value, now: i64) -> Output {
    let id = args["task_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (2, "task_id is required".to_owned()))?;
    let clear =
        |s: &str| s == "-" || s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("null");
    let missing = || err(format!("no such task: {id}"));
    match cmd {
        "assign" => {
            let raw = args["profile"]
                .as_str()
                .ok_or_else(|| (2, "profile is required".to_owned()))?;
            let profile = (!clear(raw)).then_some(raw);
            if !super::kanban_db::assign_task(db, id, profile, now)
                .map_err(|e| err(format!("kanban: {e}")))?
            {
                return Err(missing());
            }
            Ok(format!(
                "Assigned {id} to {}",
                profile.unwrap_or("(unassigned)")
            ))
        }
        "set-model" => {
            for key in ["model", "provider"] {
                if !args[key].is_null() && !args[key].is_string() {
                    return Err((2, format!("kanban: {key} must be a string")));
                }
            }
            let model = args["model"]
                .as_str()
                .filter(|s| !s.is_empty() && !clear(s));
            let provider = args["provider"].as_str();
            if !super::kanban_db::set_model_override(db, id, model, provider, now)
                .map_err(|e| (2, format!("kanban: {e}")))?
            {
                return Err(missing());
            }
            if let Some(model) = model {
                let label = match provider.filter(|s| !s.is_empty()) {
                    Some(p) => format!("{p}:{model}"),
                    None => model.to_owned(),
                };
                Ok(format!(
                    "Set model override on {id}: {label} (applies on next dispatch)"
                ))
            } else {
                Ok(format!(
                    "Cleared model override on {id} (worker uses its profile default)"
                ))
            }
        }
        _ => Err((2, format!("unknown assignment action: {cmd}"))),
    }
}

#[cfg(test)]
mod assignment_cli_tests {
    use super::*;
    #[test]
    fn model_and_assignee_cli() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        db.execute_batch(
            "INSERT INTO tasks(id,title,status,created_at) VALUES('t','Task','ready',1)",
        )
        .unwrap();
        let mut act = |words: &[&str]| {
            let Parse::Args(args) = parse(words).unwrap() else {
                panic!()
            };
            assignment(&mut db, words[0], &args, 2)
        };
        assert_eq!(act(&["assign", "t", "Dev"]).unwrap(), "Assigned t to Dev");
        for sentinel in ["-", "None", "NULL"] {
            assert_eq!(
                act(&["assign", "t", sentinel]).unwrap(),
                "Assigned t to (unassigned)"
            );
        }
        assert_eq!(
            act(&["set-model", "t", "m", "--provider", "anthropic"]).unwrap(),
            "Set model override on t: anthropic:m (applies on next dispatch)"
        );
        assert_eq!(
            act(&["set-model", "t", "--provider", "anthropic"])
                .unwrap_err()
                .0,
            2
        );
        assert_eq!(
            act(&["set-model", "t"]).unwrap(),
            "Cleared model override on t (worker uses its profile default)"
        );
        assert_eq!(
            act(&["assign", "unknown", "Dev"]).unwrap_err(),
            (1, "no such task: unknown".to_owned())
        );
        assert_eq!(
            act(&["set-model", "unknown", "NONE"]).unwrap_err(),
            (1, "no such task: unknown".to_owned())
        );
        assert!(db.query_row("SELECT assignee IS NULL AND model_override IS NULL AND provider_override IS NULL FROM tasks WHERE id='t'",[],|r|r.get::<_,bool>(0)).unwrap());
    }
}

fn complete(db: &mut Connection, args: &Value, now: i64) -> Output {
    use super::kanban_db::{complete_task, Completion};
    let ids: Vec<_> = args["task_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if ids.is_empty() {
        return Err(err("at least one task_id is required"));
    }
    let summary = args["summary"].as_str();
    let raw = args["metadata"].as_str().filter(|s| !s.is_empty());
    if ids.len() > 1 && (summary.is_some_and(|s| !s.is_empty()) || raw.is_some()) {
        return Err((2, "--summary and --metadata require a single task".into()));
    }
    let metadata = raw
        .map(serde_json::from_str::<Value>)
        .transpose()
        .map_err(|e| (2, format!("kanban: --metadata: {e}")))?;
    if metadata.as_ref().is_some_and(|v| !v.is_object()) {
        return Err((2, "kanban: --metadata: must be a JSON object".into()));
    }
    let cwd = env::current_dir().ok();
    let mut lines = Vec::new();
    let mut failed = false;
    for id in ids {
        let outcome = expected_run(id).map_err(|(_, e)| e).and_then(|run| {
            complete_task(
                db,
                id,
                Completion {
                    result: args["result"].as_str(),
                    summary,
                    metadata: metadata.as_ref(),
                    expected_run_id: run,
                    force: args["force"] == true,
                    caller_cwd: cwd.as_deref(),
                    ..Default::default()
                },
                now,
            )
        });
        match outcome {
            Ok(true) => lines.push(format!("Completed {id}")),
            other => {
                failed = true;
                let reason = other
                    .err()
                    .unwrap_or_else(|| "unknown id, stale run or terminal state".to_owned());
                lines.push(format!("cannot complete {id}: {reason}"));
            }
        }
    }
    let out = lines.join("\n");
    if failed {
        Err(err(out))
    } else {
        Ok(out)
    }
}

#[cfg(test)]
mod completion_cli_tests {
    use super::*;
    #[test]
    fn per_task_options_checked_before_write() {
        let mut db = Connection::open_in_memory().unwrap();
        for raw in [
            json!({"task_ids":["x","y"],"summary":"a"}),
            json!({"task_ids":["x"],"metadata":"[]"}),
        ] {
            assert_eq!(complete(&mut db, &raw, 1).unwrap_err().0, 2);
        }
    }
}

fn park_message(db: &Connection, id: &str, kind: Option<&str>, suffix: &str) -> Output {
    let (status, landed) = db
        .query_row(
            "SELECT status,block_kind FROM tasks WHERE id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .map_err(err)?;
    Ok(match status.as_str() {
        "todo" => format!("{id} → todo (dependency wait){suffix}"),
        "blocked" if kind == Some("dependency") => {
            format!("Blocked {id} as needs_input (no open parent to wait on){suffix}")
        }
        "triage" => {
            let verdict = if landed.as_deref() == Some("needs_input") {
                "needs a human decision"
            } else {
                "orchestration attention needed"
            };
            format!("{id} → triage (unblock loop detected — {verdict}){suffix}")
        }
        _ => format!("Blocked {id}{suffix}"),
    })
}

fn parking(db: &mut Connection, cmd: &str, args: &Value, now: i64) -> Output {
    use super::{kanban_db as tasks, kanban_db_schedule as schedule};
    let prefix = match cmd {
        "block" => "BLOCKED",
        "schedule" => "SCHEDULED",
        "unblock" => {
            if env::var_os("AMATERAS_KANBAN_TASK").is_some_and(|s| !s.is_empty()) {
                return Err(err("kanban unblock is orchestrator-only; workers must hand off their assigned task"));
            }
            "UNBLOCK"
        }
        _ => return Err((2, format!("unknown parking action: {cmd}"))),
    };
    let text = if cmd == "unblock" {
        args["reason"].as_str().unwrap_or_default().to_owned()
    } else {
        args["reason"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let reason = (!text.trim().is_empty()).then_some(text.trim());
    let suffix = reason.map(|s| format!(": {s}")).unwrap_or_default();
    let until = args["until"].as_str();
    let kind = args["kind"].as_str();
    if cmd == "schedule" {
        schedule::resolve_deadline(reason, until)
            .map_err(|e| err(format!("kanban schedule: {e}")))?;
    }
    if cmd == "block"
        && kind.is_some_and(|k| !super::kanban_constants::VALID_BLOCK_KINDS.contains(&k))
    {
        return Err((2, "invalid block kind".into()));
    }
    let mut ids = Vec::new();
    let key = if cmd == "unblock" {
        "task_ids"
    } else {
        ids.push(
            args["task_id"]
                .as_str()
                .ok_or_else(|| err("at least one task_id is required"))?,
        );
        "ids"
    };
    for v in args[key].as_array().into_iter().flatten() {
        ids.push(v.as_str().ok_or_else(|| err("invalid task_id"))?);
    }
    if ids.is_empty() || ids.iter().any(|s| s.is_empty()) {
        return Err(err("at least one task_id is required"));
    }
    // Check the complete worker scope before recording even the first audit comment.
    let runs = ids
        .iter()
        .map(|id| expected_run(id))
        .collect::<Result<Vec<_>, _>>()?;
    let author = profile();
    let mut messages = Vec::new();
    let mut failed = false;
    for (id, expected) in ids.into_iter().zip(runs) {
        let changed = match cmd {
            "block" => tasks::block_task(db, id, reason, kind, expected, now).map_err(err)?,
            "schedule" => schedule::schedule_task(db, id, reason, expected, until).map_err(err)?,
            _ => tasks::unblock_task(db, id, now).map_err(err)?,
        };
        if !changed {
            failed = true;
            let hint = if cmd == "unblock" {
                " (not blocked/scheduled?)"
            } else {
                ""
            };
            messages.push(format!("cannot {cmd} {id}{hint}"));
            continue;
        }
        // A stale run or a refused transition must not leave a comment.
        if let Some(reason) = reason {
            tasks::add_comment(db, id, &author, &format!("{prefix}: {reason}"), now)
                .map_err(|e| err(format!("{cmd} {id} succeeded but its comment failed: {e}")))?;
        }
        messages.push(match cmd {
            "block" => park_message(db, id, kind, &suffix)?,
            "schedule" => format!("Scheduled {id}{suffix}"),
            _ => format!("Unblocked {id}{suffix}"),
        });
    }
    let out = messages.join("\n");
    if failed {
        Err(err(out))
    } else {
        Ok(out)
    }
}

#[cfg(test)]
mod park_cli_tests {
    use super::*;
    fn park_args(words: &[&str]) -> Value {
        let Parse::Args(v) = parse(words).unwrap() else {
            panic!()
        };
        v
    }
    #[test]
    fn bulk_deadline_preflight_and_manual_resume() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at) VALUES('a','A','ready',1),('b','B','todo',1)").unwrap();
        let bad = park_args(&["schedule", "a", "wait", "--until", "bad", "--ids", "b"]);
        assert!(parking(&mut db, "schedule", &bad, 2).is_err());
        assert!(super::super::kanban_db::list_events(&db, "a")
            .unwrap()
            .is_empty());
        let good = park_args(&[
            "schedule",
            "a",
            "wait",
            "--until",
            "2031-04-01T12:00Z",
            "--ids",
            "b",
        ]);
        assert_eq!(
            parking(&mut db, "schedule", &good, 3).unwrap(),
            "Scheduled a: wait\nScheduled b: wait"
        );
        let resume = park_args(&["unblock", "a", "b", "--reason", "ok"]);
        assert_eq!(
            parking(&mut db, "unblock", &resume, 4).unwrap(),
            "Unblocked a: ok\nUnblocked b: ok"
        );
        let comments = super::super::kanban_db::list_comments(&db, "b").unwrap();
        assert_eq!(comments[0].body, "SCHEDULED: wait");
        assert_eq!(comments[1].body, "UNBLOCK: ok");
    }
    #[test]
    fn block_reports_actual_landing_and_rejects_duplicate_comment() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at) VALUES('a','A','ready',1)")
            .unwrap();
        let request = park_args(&["block", "a", "need", "help", "--kind", "dependency"]);
        assert_eq!(
            parking(&mut db, "block", &request, 2).unwrap(),
            "Blocked a as needs_input (no open parent to wait on): need help"
        );
        assert!(parking(&mut db, "block", &request, 3).is_err());
        assert_eq!(
            super::super::kanban_db::list_comments(&db, "a")
                .unwrap()
                .len(),
            1
        );
    }
}

fn review(db: &mut Connection, cmd: &str, args: &Value, now: i64) -> Output {
    use super::kanban_db::{
        review_redact, review_reopen_task, review_request, review_request_changes, ReviewLocal,
        ReviewRequest,
    };
    if cmd == "reopen-review" {
        let ids = args["task_ids"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| err("at least one task_id is required"))?;
        let reason = args["reason"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(review_redact);
        let mut lines = vec![];
        let mut failed = false;
        for raw in ids {
            let id = raw
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| err("invalid task id"))?;
            if !review_reopen_task(db, id, now).map_err(err)? {
                failed = true;
                lines.push(format!("cannot reopen {id} (not in review?)"));
                continue;
            }
            if let Some(reason) = &reason {
                super::kanban_db::add_comment(
                    db,
                    id,
                    &profile(),
                    &format!("CHANGES REQUESTED: {reason}"),
                    now,
                )
                .map_err(err)?;
                lines.push(format!("Reopened {id}: {reason}"));
            } else {
                lines.push(format!("Reopened {id}"));
            }
        }
        let output = lines.join("\n");
        return if failed { Err(err(output)) } else { Ok(output) };
    }
    let id = args["task_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| err("task id is required"))?;
    match cmd {
        "request-review" => {
            let summary = args["summary"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let metadata = match &args["metadata"] {
                Value::Null => None,
                Value::String(s) if s.is_empty() => None,
                Value::String(s) => {
                    let value: Value = serde_json::from_str(s)
                        .map_err(|e| (2, format!("kanban: --metadata: {e}")))?;
                    if !value.is_object() {
                        return Err((2, "kanban: --metadata: must be a JSON object".into()));
                    }
                    Some(value)
                }
                _ => return Err((2, "kanban: --metadata: expected JSON text".into())),
            };
            let request = ReviewRequest {
                summary,
                metadata,
                reviewer: args["reviewer"].as_str(),
                expected_run_id: expected_run(id)?,
                force: args["force"] == true,
            };
            let persisted = review_request(db, id, request, now, &ReviewLocal)
                .map_err(|why| err(format!("cannot request review for {id}: {why}")))?;
            Ok(match persisted {
                Some(text) => format!("Requested review for {id}: {text}"),
                None => format!("Requested review for {id}"),
            })
        }
        "request-changes" => {
            let reason = args["reason"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ");
            let actor = review_request_changes(db, id, &reason, expected_run(id)?, now)
                .map_err(|why| err(format!("cannot request changes for {id}: {why}")))?;
            Ok(format!("Requested changes for {id}; routed to {actor}"))
        }
        _ => Err((2, format!("unknown review action: {cmd}"))),
    }
}
#[cfg(test)]
mod review_cli_tests {
    use super::*;
    #[test]
    fn review_rejects_invalid_metadata_and_reopens_in_bulk() {
        let mut db = Connection::open_in_memory().unwrap();
        init_db(&mut db).unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at) VALUES('a','A','review',0),('b','B','ready',0)").unwrap();
        let Parse::Args(args) = parse(&["request-review", "b", "--metadata", "[]"]).unwrap() else {
            panic!()
        };
        assert_eq!(
            review(&mut db, "request-review", &args, 1).unwrap_err().0,
            2
        );
        let Parse::Args(args) =
            parse(&["reopen-review", "a", "b", "--reason", "fix tests"]).unwrap()
        else {
            panic!()
        };
        let (rc, out) = review(&mut db, "reopen-review", &args, 2).unwrap_err();
        assert_eq!(rc, 1);
        assert_eq!(
            out,
            "Reopened a: fix tests\ncannot reopen b (not in review?)"
        );
        assert_eq!(
            super::super::kanban_db::list_comments(&db, "a").unwrap()[0].body,
            "CHANGES REQUESTED: fix tests"
        );
    }
}

fn life_words<'a>(args: &'a Value, key: &str) -> Vec<&'a str> {
    args[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}
fn life_workspace(task: &Value, db_file: Option<&str>) -> rusqlite::Result<Option<String>> {
    use std::path::{Component, Path};
    let invalid = |s: &str| rusqlite::Error::InvalidParameterName(s.into());
    let id = task["id"]
        .as_str()
        .ok_or_else(|| invalid("missing identifier"))?;
    if id.is_empty()
        || matches!(id, "." | "..")
        || id.contains(['/', '\\', ':'])
        || id.chars().any(char::is_control)
    {
        return Err(invalid("invalid task identifier"));
    }
    let kind = task["workspace_kind"].as_str().unwrap_or("scratch");
    let raw = task["workspace_path"].as_str().unwrap_or_default();
    let path = if raw.is_empty() {
        if !matches!(kind, "scratch" | "") {
            return Err(invalid(
                "workspace must be prepared by the authorized host before claiming",
            ));
        }
        let root = if let Some(override_root) =
            env::var_os("AMATERAS_KANBAN_WORKSPACES_ROOT").filter(|s| !s.is_empty())
        {
            PathBuf::from(override_root)
        } else {
            let dir = db_file
                .filter(|s| !s.is_empty())
                .and_then(|s| Path::new(s).parent())
                .ok_or_else(|| invalid("missing board directory"))?;
            if dir.parent().is_some_and(|p| p.ends_with("kanban/boards")) {
                dir.join("workspaces")
            } else {
                dir.join("kanban/workspaces")
            }
        };
        let path = root.join(id);
        if !root.is_absolute()
            || root.parent().is_none()
            || path.ancestors().any(Path::is_symlink)
            || path.components().any(|c| c == Component::ParentDir)
        {
            return Err(invalid("unsafe scratch workspace"));
        }
        std::fs::create_dir_all(&path).map_err(|e| invalid(&e.to_string()))?;
        path
    } else {
        let p = PathBuf::from(raw);
        if !matches!(kind, "scratch" | "" | "dir" | "worktree")
            || !p.is_absolute()
            || p.components().any(|c| c == Component::ParentDir)
            || !p.is_dir()
            || p.is_symlink()
        {
            return Err(invalid("expected an existing absolute workspace directory"));
        }
        if kind == "worktree" && (!p.join(".git").is_file() || p.join(".git").is_symlink()) {
            return Err(invalid("worktree must be prepared by the authorized host"));
        }
        p
    };
    Ok(Some(
        path.to_str()
            .ok_or_else(|| invalid("invalid workspace path"))?
            .into(),
    ))
}
fn lifecycle(db: &mut Connection, cmd: &str, args: &Value, now: i64) -> Output {
    use super::kanban_db as kb;
    super::kanban_db_connect::check_write(db).map_err(err)?;
    let id = args["task_id"].as_str().unwrap_or_default();
    if matches!(cmd, "claim" | "promote") && id.is_empty() {
        return Err((2, "task_id is required".into()));
    }
    let scoped = env::var_os("AMATERAS_KANBAN_TASK").is_some_and(|v| !v.is_empty());
    if scoped {
        return Err(err("worker cannot perform operator lifecycle actions"));
    }
    match cmd {
        "claim" => {
            let file = db.path().map(str::to_owned);
            let claimed = kb::life_claim(
                db,
                id,
                args["ttl"].as_i64(),
                (None, None),
                now,
                false,
                |task| life_workspace(task, file.as_deref()),
            )
            .map_err(err)?;
            if let Some(task) = claimed {
                return Ok(format!(
                    "Claimed {id}\nWorkspace: {}",
                    task["workspace_path"].as_str().unwrap_or_default()
                ));
            }
            let row = rows(
                db,
                "SELECT status,claim_lock IS NOT NULL AS locked FROM tasks WHERE id=?",
                [id],
            )
            .map_err(err)?
            .pop()
            .ok_or_else(|| err(format!("no such task: {id}")))?;
            let lock = if row["locked"] == 1 {
                "(held)"
            } else {
                "(none)"
            };
            Err(err(format!(
                "cannot claim {id}: status={} lock={lock}",
                row["status"].as_str().unwrap_or_default()
            )))
        }
        "promote" => {
            let dry = args["dry_run"] == true;
            let words = life_words(args, "reason");
            let reason = (!words.is_empty()).then(|| words.join(" ").trim().to_owned());
            let mut seen = std::collections::BTreeSet::new();
            let mut report = Vec::new();
            let mut lines = Vec::new();
            let mut failed = false;
            let author = profile();
            for tid in std::iter::once(id).chain(life_words(args, "ids")) {
                if !seen.insert(tid) {
                    continue;
                }
                let (ok, message) =
                    kb::promote_task(db, tid, &author, reason.as_deref(), dry, now).map_err(err)?;
                report.push(json!({"task_id":tid,"promoted":ok,"dry_run":dry,"reason":reason,"error":message}));
                if ok {
                    let (label, tag) = if dry {
                        ("Would promote", " (dry)")
                    } else {
                        ("Promoted", "")
                    };
                    let suffix = reason
                        .as_ref()
                        .filter(|s| !s.is_empty())
                        .map(|s| format!(": {s}"))
                        .unwrap_or_default();
                    lines.push(format!("{label} {tid} -> ready{tag}{suffix}"));
                } else {
                    failed = true;
                    lines.push(format!(
                        "cannot promote {tid}: {}",
                        message.as_deref().unwrap_or_default()
                    ));
                }
            }
            let out = if args["json"] == true {
                if report.len() == 1 {
                    report[0].to_string()
                } else {
                    Value::Array(report).to_string()
                }
            } else {
                lines.join("\n")
            };
            if failed {
                Err(err(out))
            } else {
                Ok(out)
            }
        }
        "archive" => {
            let ids = life_words(args, "task_ids");
            let purge = life_words(args, "purge_ids");
            if !ids.is_empty() && !purge.is_empty() {
                return Err(err(
                    "choose either task_ids to archive or --rm archived task_ids",
                ));
            }
            if ids.is_empty() && purge.is_empty() {
                return Err(err("at least one task_id is required"));
            }
            let delete = !purge.is_empty();
            let mut lines = Vec::new();
            let mut failed = false;
            for tid in if delete { purge } else { ids } {
                let result = if delete {
                    kb::delete_archived_task(db, tid)
                } else {
                    kb::archive_task(db, tid, now)
                };
                match result {
                    Ok(true) => lines.push(format!(
                        "{} {tid}",
                        if delete { "Deleted" } else { "Archived" }
                    )),
                    Ok(false) => {
                        failed = true;
                        lines.push(if delete {
                            format!("cannot delete {tid} (must already be archived)")
                        } else {
                            format!("cannot archive {tid}")
                        });
                    }
                    Err(e) => {
                        failed = true;
                        lines.push(format!(
                            "cannot {} {tid}: {e}",
                            if delete { "delete" } else { "archive" }
                        ));
                    }
                }
            }
            let out = lines.join("\n");
            if failed {
                Err(err(out))
            } else {
                Ok(out)
            }
        }
        _ => Err((2, "unknown lifecycle command".into())),
    }
}
#[cfg(test)]
mod life_cli_tests {
    use super::*;
    #[test]
    fn bulk_reports_and_explicit_deletion() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)
            .unwrap();
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at) VALUES('a','A','todo',0),('b','B','blocked',0)").unwrap();
        let Parse::Args(args) = parse(&[
            "promote",
            "a",
            "ok",
            "--ids",
            "b",
            "a",
            "--dry-run",
            "--json",
        ])
        .unwrap() else {
            panic!()
        };
        let v: Value =
            serde_json::from_str(&lifecycle(&mut db, "promote", &args, 10).unwrap()).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2);
        assert_eq!(v[1]["dry_run"], true);
        assert!(super::super::kanban_db::list_events(&db, "a")
            .unwrap()
            .is_empty());
        let args = json!({"task_id":"a","json":true,"reason":["go","ahead"]});
        let v: Value =
            serde_json::from_str(&lifecycle(&mut db, "promote", &args, 11).unwrap()).unwrap();
        assert_eq!(v["reason"], "go ahead");
        assert!(lifecycle(&mut db, "archive", &json!({"purge_ids":["a"]}), 12).is_err());
        assert_eq!(
            lifecycle(&mut db, "archive", &json!({"task_ids":["a"]}), 13).unwrap(),
            "Archived a"
        );
        assert_eq!(
            lifecycle(&mut db, "archive", &json!({"purge_ids":["a"]}), 14).unwrap(),
            "Deleted a"
        );
    }
}
