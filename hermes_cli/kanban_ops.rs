//! Maintenance and dispatcher CLI. Embedders own worker launch, file cleanup
//! and cancellation, and must authorize each requested operation.
use super::{
    kanban_db::list_events,
    kanban_db_connect::{check_write, init_db},
    kanban_output::{fmt_ts, print_json},
};
use crate::cron::jobs_time::now_epoch;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};
use std::{fmt::Write, path::Path, time::Duration};
pub type Output = Result<String, (i32, String)>;
fn err(e: impl ToString) -> (i32, String) {
    (1, e.to_string())
}
fn render(v: &Value) -> Output {
    let mut buf = Vec::new();
    print_json(&mut buf, v, true).map_err(err)?;
    Ok(String::from_utf8_lossy(&buf).trim_end().to_owned())
}
pub trait OpsHost {
    fn authorized(&self, operation: &str, args: &Value) -> bool;
    /// Use configured caps with explicit --max taking precedence, and honor dry_run.
    fn dispatch_once(&mut self, _db: &mut Connection, _args: &Value) -> Result<Value, String> {
        Err("dispatcher unavailable".into())
    }
    fn emit(&mut self, _line: &str) {}
    /// Wait for the interval or cancellation. False stops the loop.
    fn wait(&mut self, _delay: Duration) -> bool {
        false
    }
    fn pidfile(&mut self, _path: &str, _pid: Option<u32>) -> Result<(), String> {
        Err("pidfile unavailable".into())
    }
    /// Verify managed containment and sharing. Git worktrees must be clean and fully pushed.
    fn cleanup_workspace(&mut self, _db: &Connection, _task: &Value) -> Result<bool, String> {
        Ok(false)
    }
    fn cleanup_worker_logs(&mut self, _older_than_seconds: i64) -> Result<usize, String> {
        Ok(0)
    }
}
fn nonempty(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
fn payload(v: &Value) -> String {
    if v.is_null()
        || v.as_bool() == Some(false)
        || v.as_i64() == Some(0)
        || v.as_str() == Some("")
        || v.as_object().is_some_and(|o| o.is_empty())
        || v.as_array().is_some_and(Vec::is_empty)
    {
        String::new()
    } else {
        format!(" {v}")
    }
}
fn events(
    db: &Connection,
    cmd: &str,
    a: &Value,
    mut host: Option<&mut dyn OpsHost>,
    interval: Duration,
) -> Output {
    let tail = cmd == "tail";
    let id = nonempty(&a["task_id"]).unwrap_or_default();
    if tail && id.is_empty() {
        return Err((2, "kanban tail: task_id is required".into()));
    }
    let mut cursor = if tail {
        0i64
    } else {
        db.query_row("SELECT coalesce(max(id),0) FROM task_events", [], |r| {
            r.get(0)
        })
        .map_err(err)?
    };
    let kinds = nonempty(&a["kinds"])
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let mut out = if tail {
        format!("Tailing events for {id}. Ctrl-C to stop.")
    } else {
        format!(
            "Watching kanban events (initial board '{}'). Ctrl-C to stop.",
            nonempty(&a["board"]).unwrap_or("default")
        )
    };
    loop {
        if let Some(h) = host.as_ref() {
            if !h.authorized(cmd, a) {
                return Err(err("event stream denied"));
            }
        }
        if tail {
            for e in list_events(db, id).map_err(err)? {
                if e.id > cursor {
                    let _ = write!(
                        out,
                        "\n[{}] {}{}",
                        fmt_ts(Some(e.created_at)),
                        e.kind,
                        payload(&e.payload)
                    );
                    cursor = e.id;
                }
            }
        } else {
            let mut st=db.prepare("SELECT e.id,e.task_id,e.kind,e.payload,e.created_at,t.assignee,t.tenant
                FROM task_events e LEFT JOIN tasks t ON t.id=e.task_id WHERE e.id>? ORDER BY e.id LIMIT 200").map_err(err)?;
            let mut rows = st.query([cursor]).map_err(err)?;
            while let Some(r) = rows.next().map_err(err)? {
                cursor = r.get(0).map_err(err)?;
                let task: String = r.get(1).map_err(err)?;
                let kind: String = r.get(2).map_err(err)?;
                let who: Option<String> = r.get(5).map_err(err)?;
                let tenant: Option<String> = r.get(6).map_err(err)?;
                if (!kinds.is_empty() && !kinds.contains(&kind.as_str()))
                    || nonempty(&a["assignee"]).is_some_and(|s| Some(s) != who.as_deref())
                    || nonempty(&a["tenant"]).is_some_and(|s| Some(s) != tenant.as_deref())
                {
                    continue;
                }
                let data = r
                    .get::<_, Option<String>>(3)
                    .ok()
                    .flatten()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .unwrap_or_default();
                let ts = r
                    .get::<_, i64>(4)
                    .ok()
                    .or_else(|| r.get::<_, String>(4).ok()?.parse().ok());
                let _ = write!(
                    out,
                    "\n[{}] {task:10} {kind:18} (@{}){}",
                    fmt_ts(ts),
                    who.as_deref().unwrap_or("-"),
                    payload(&data)
                );
            }
        }
        let Some(h) = host.as_mut() else {
            return Ok(out);
        };
        if !out.is_empty() {
            h.emit(out.trim_start_matches('\n'));
            out.clear();
        }
        if !h.wait(interval) {
            return Ok("(stopped)".into());
        }
    }
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn display_dispatch(r: &Value, dry: bool) -> String {
    let mut out = format!("Reclaimed:    {}", r["reclaimed"]);
    for (key, label) in [
        ("crashed", "Crashed:"),
        ("timed_out", "Timed out:"),
        ("stale", "Stale:"),
        ("auto_blocked", "Auto-blocked:"),
    ] {
        let tasks = items(&r[key]);
        let _ = write!(out, "\n{label:13} {}", tasks.len());
        if !tasks.is_empty() {
            let _ = write!(
                out,
                "\n  {}",
                tasks
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    let _ = write!(
        out,
        "\nPromoted:     {}\nSpawned:      {}",
        r["promoted"],
        items(&r["spawned"]).len()
    );
    for task in items(&r["spawned"]) {
        let _ = write!(
            out,
            "\n  - {}  ->  {}  @ {}{}",
            nonempty(&task["task_id"]).unwrap_or("-"),
            nonempty(&task["assignee"]).unwrap_or("-"),
            nonempty(&task["workspace"]).unwrap_or("-"),
            if dry { " (dry)" } else { "" }
        );
    }
    for k in [
        "reaped_terminal_workers",
        "auto_assigned_default",
        "skipped_unassigned",
        "skipped_per_profile_capped",
        "skipped_nonspawnable",
        "respawn_guarded",
        "rate_limited",
    ] {
        if !items(&r[k]).is_empty() {
            let _ = write!(out, "\n{k}: {}", r[k]);
        }
    }
    if r["skipped_locked"] == true {
        out.push_str("\nSkipped: another dispatcher holds this board's lock (no writes this tick)");
    }
    if !r["memory_pressure"].is_null() && r["memory_pressure"] != false && r["memory_pressure"] != 0
    {
        let _ = write!(
            out,
            "\nMemory pressure {}: new workers restricted this tick",
            r["memory_pressure"]
        );
    }
    out
}
fn gc(db: &mut Connection, a: &Value, h: &mut dyn OpsHost) -> Output {
    let events = a["event_retention_days"].as_i64().unwrap_or(30);
    let logs = a["log_retention_days"].as_i64().unwrap_or(30);
    if events < 0 || logs < 0 {
        return Err((
            2,
            "kanban gc: retention days must be >= 0 (0 disables that sweep)".into(),
        ));
    }
    let mut workspaces = 0;
    let mut st=db.prepare("SELECT id,workspace_kind,workspace_path,branch_name FROM tasks WHERE status='archived' AND workspace_kind IN ('scratch','worktree')").map_err(err)?;
    let rows = st
        .query_map([], |r| {
            let id: String = r.get(0)?;
            let kind: String = r.get(1)?;
            let path: Option<String> = r.get(2)?;
            let branch: Option<String> = r.get(3)?;
            Ok(json!({"id":id,"workspace_kind":kind,"workspace_path":path,"branch_name":branch}))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    drop(st);
    for task in rows {
        if !h.authorized("gc", a) {
            return Err(err("cleanup denied"));
        }
        if h.cleanup_workspace(db, &task).map_err(err)? {
            workspaces += 1;
        }
    }
    check_write(db).map_err(err)?;
    if !h.authorized("gc", a) {
        return Err(err("cleanup denied"));
    }
    let mut removed = 0;
    if events > 0 {
        let cutoff = (now_epoch() as i64).saturating_sub(events.saturating_mul(86400));
        removed=db.execute("DELETE FROM task_events WHERE created_at<? AND kind!='decomposed' AND task_id IN (SELECT id FROM tasks WHERE status IN ('done','archived'))",[cutoff]).map_err(err)?;
    }
    let n = if logs == 0 {
        0
    } else {
        h.cleanup_worker_logs(logs.saturating_mul(86400))
            .map_err(err)?
    };
    Ok(format!(
        "GC complete: {workspaces} workspace(s), {removed} event row(s), {n} log file(s) removed"
    ))
}
pub fn dispatch_ops(
    db: &mut Connection,
    cmd: &str,
    args: &Value,
    mut host: Option<&mut dyn OpsHost>,
) -> Output {
    let secs = args["interval"]
        .as_f64()
        .unwrap_or(if cmd == "daemon" { 5.0 } else { 1.0 })
        .max(0.1);
    let interval = Duration::try_from_secs_f64(secs).map_err(err)?;
    match cmd{
        "tail"|"watch"=>return events(db,cmd,args,host,interval),
        "daemon" if args["force"]!=true=>return Err((2,"amateras kanban daemon: DEPRECATED — the dispatcher runs inside the gateway. Use --force only if the gateway is unavailable.".into())),
        "dispatch"|"daemon"|"gc"=>{},
        _=>return Err((2,format!("unknown kanban operation: {cmd}"))),
    }
    check_write(db).map_err(err)?;
    let Some(h) = host.take() else {
        return Err(err("kanban operation requires an authorized host"));
    };
    if !h.authorized(cmd, args) {
        return Err(err("kanban operation not authorized"));
    }
    if cmd == "gc" {
        return gc(db, args, h);
    }
    if cmd == "dispatch" {
        let r = h.dispatch_once(db, args).map_err(err)?;
        return if args["json"] == true {
            render(&r)
        } else {
            Ok(display_dispatch(&r, args["dry_run"] == true))
        };
    }
    init_db(db).map_err(err)?;
    let pidfile = nonempty(&args["pidfile"]);
    let created = pidfile.is_some_and(|p| h.pidfile(p, Some(std::process::id())).is_ok());
    h.emit("Kanban dispatcher running STANDALONE via --force. Concurrent gateway dispatch can race for claims.");
    let mut bad = 0u64;
    let mut warned = 0i64;
    let result = (|| -> Output {
        loop {
            check_write(db).map_err(err)?;
            if !h.authorized(cmd, args) {
                return Err(err("dispatcher denied"));
            }
            let r = h.dispatch_once(db, args).map_err(err)?;
            let now = now_epoch() as i64;
            let waiting =
                !items(&r["skipped_unassigned"]).is_empty() || r["has_spawnable_ready"] == true;
            bad = if waiting && items(&r["spawned"]).is_empty() {
                bad + 1
            } else {
                0
            };
            if bad >= 6 && now - warned >= 300 {
                h.emit(&format!("[{}] WARN dispatcher stuck: ready queue non-empty for {bad} consecutive ticks but 0 workers spawned successfully.",fmt_ts(Some(now))));
                warned = now;
            }
            if args["verbose"] == true
                && (r["reclaimed"].as_u64().unwrap_or(0) > 0
                    || r["promoted"].as_u64().unwrap_or(0) > 0
                    || ["crashed", "timed_out", "stale", "auto_blocked", "spawned"]
                        .iter()
                        .any(|k| !items(&r[*k]).is_empty()))
            {
                h.emit(&display_dispatch(&r, false));
            }
            if !h.wait(interval) {
                break;
            }
        }
        Ok("(dispatcher stopped)".into())
    })();
    if created {
        if let Some(p) = pidfile {
            let _ = h.pidfile(p, None);
        }
    }
    result
}
fn integrity(db: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut st = db.prepare("PRAGMA integrity_check")?;
    let rows = st.query_map([], |r| r.get(0))?;
    rows.collect()
}
fn healthy(messages: &[String]) -> bool {
    messages.len() == 1 && messages[0].trim().eq_ignore_ascii_case("ok")
}
fn repairable(messages: &[String]) -> Option<Vec<String>> {
    let mut names = vec![];
    for m in messages {
        let msg = m.trim();
        if msg.is_empty() {
            continue;
        }
        let name = if let Some(n) = msg.strip_prefix("wrong # of entries in index ") {
            n
        } else {
            let (row, n) = msg
                .strip_prefix("row ")?
                .split_once(" missing from index ")?;
            row.parse::<u64>().ok()?;
            n
        }
        .trim();
        if name.is_empty() || name.contains('\0') {
            return None;
        }
        if !names.iter().any(|n: &String| n == name) {
            names.push(name.to_owned());
        }
    }
    (!names.is_empty()).then_some(names)
}
fn report(v: &Value, a: &Value) -> Output {
    let status = v["status"].as_str().unwrap_or("corrupt");
    let path = v["db_path"].as_str().unwrap_or_default();
    let msg = if a["json"] == true {
        render(v)?
    } else {
        match status{
        "ok"=>format!("{path}: integrity_check ok — no repair needed."),
        "missing"=>format!("No kanban DB at {path} — nothing to repair."),
        "repaired"=>format!("{path}: repaired.\n  reindexed: {}\n  pre-repair backup: {}\n  integrity_check now ok.",v["reindexed"],v["backup_path"]),
        _=>format!("{path}: CORRUPT.\n  {}\n  Post-repair: {}\n  Backup: {}\nRecover manually on a separate copy.",v["messages"],v["post_repair_messages"],v["backup_path"]),
    }
    };
    if status == "corrupt" {
        Err((1, msg))
    } else {
        Ok(msg)
    }
}
/// Never initialize a missing board, run migrations or repair non-index damage.
/// Hold an IMMEDIATE transaction over the probe, backup and recheck.
pub fn repair(path: &Path, args: &Value) -> Output {
    let mut v = json!({"status":"missing","db_path":path.to_string_lossy(),"messages":[],"post_repair_messages":[],"backup_path":null,"reindexed":[]});
    if path.is_symlink() {
        return Err(err("linked database refused"));
    }
    if !path.try_exists().map_err(err)? || path.metadata().map_err(err)?.len() == 0 {
        return report(&v, args);
    }
    let mut db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(err)?;
    check_write(&db).map_err(err)?;
    db.execute_batch("PRAGMA trusted_schema=OFF").map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let messages = integrity(&tx).map_err(err)?;
    v["messages"] = json!(messages);
    if healthy(&messages) {
        v["status"] = json!("ok");
        return report(&v, args);
    }
    v["status"] = json!("corrupt");
    let mut backup = path.as_os_str().to_os_string();
    backup.push(format!(
        ".corrupt.{}.{}.bak",
        std::process::id(),
        now_epoch().to_bits()
    ));
    let backup = std::path::PathBuf::from(backup);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    drop(opts.open(&backup).map_err(err)?);
    let copy = || -> rusqlite::Result<()> {
        let src = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut dst = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        check_write(&dst)?;
        let job = rusqlite::backup::Backup::new(&src, &mut dst)?;
        job.run_to_completion(128, Duration::from_millis(10), None)
    };
    if let Err(e) = copy() {
        let _ = std::fs::remove_file(&backup);
        return Err(err(format!("backup failed, no changes made: {e}")));
    }
    v["backup_path"] = json!(backup.to_string_lossy());
    let Some(names) = repairable(&messages) else {
        return report(&v, args);
    };
    for name in &names {
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?)",
                [name],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !exists {
            return report(&v, args);
        }
        check_write(&tx).map_err(err)?;
        if let Err(e) = tx.execute_batch(&format!("REINDEX \"{}\"", name.replace('"', "\"\""))) {
            v["post_repair_messages"] = json!([e.to_string()]);
            return report(&v, args);
        }
    }
    v["reindexed"] = json!(names);
    let post = integrity(&tx).map_err(err)?;
    v["post_repair_messages"] = json!(post);
    if healthy(&post) {
        tx.commit().map_err(err)?;
        v["status"] = json!("repaired");
    }
    report(&v, args)
}
crate::hermes_cli::config::readers! {
    Cfg {
        kanban => {},
    }
}

crate::native::inputs::required! {
    Caps {
        default_assignee,
    }
    HealthState {
        bad_ticks,
        last_warn_at,
    }
    Row {
        branch_name,
        id,
        workspace_kind,
        workspace_path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        kanban => {},
    }
}

crate::native::inputs::assign! {
    HealthState {
        set_bad_ticks ["bad_ticks"] => 0,
        set_last_warn_at ["last_warn_at"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_index_errors() {
        assert_eq!(
            repairable(&[
                "row 42 missing from index idx".into(),
                "wrong # of entries in index idx".into()
            ]),
            Some(vec!["idx".to_string()])
        );
        assert!(repairable(&[
            "row 4 missing from index idx".into(),
            "malformed page".into()
        ])
        .is_none());
    }
    #[test]
    fn explicit_dispatch_gate() {
        let mut db = Connection::open_in_memory().unwrap();
        assert_eq!(
            dispatch_ops(&mut db, "daemon", &json!({}), None)
                .unwrap_err()
                .0,
            2
        );
        assert!(dispatch_ops(&mut db, "dispatch", &json!({}), None).is_err());
    }
}
