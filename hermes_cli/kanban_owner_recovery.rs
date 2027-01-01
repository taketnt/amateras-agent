//! Current-run read-only fences for dispatch recovery. No process is signalled or opened.
use super::kanban_db_schedule::parse_until_iso;
use rusqlite::{Connection, OptionalExtension, Result};
use serde_json::{json, Value};
const STALE_SECONDS: i64 = 3600;
const OUTPUT: &str = " Worker's last output: ";
const PROTOCOL:&str="worker exited cleanly (rc=0) without kanban_complete, kanban_block or kanban_request_review — protocol violation. If the prior run already did the work, verify it and report it via kanban_complete (or kanban_request_review); a run without a terminal kanban call counts as failed no matter what it did.";
pub struct Admission {
    pub status: String,
    pub outcome: Option<String>,
}
pub enum Process {
    Gone,
    Unknown,
    Live(Value),
}
/// Implementations must authorize the ledger identifier; receipt fields are not trusted paths.
pub trait RecoveryHost {
    fn admission(&self, ledger: &str, session: &str, request: &str) -> Option<Admission>;
    fn host_prefix(&self) -> &str;
    fn process(&self, pid: i64) -> Process;
    fn worker_alive(&self, pid: i64, started_at: Option<&Value>) -> Option<bool>;
}
pub struct DeadWorker {
    pub kind: String,
    pub event_kind: String,
    pub event_payload: Value,
    pub protocol_violation: bool,
    pub error_text: String,
}
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}
fn epoch(v: &str) -> Option<i64> {
    let v = v.trim();
    v.parse()
        .ok()
        .or_else(|| {
            v.parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .map(|x| x as i64)
        })
        .or_else(|| parse_until_iso(v))
}
fn birth(v: &Value) -> Option<&Value> {
    (!v.is_null()).then_some(v)
}
fn event(db: &Connection, id: &str, kind: &str) -> Result<Option<Value>> {
    db.query_row(
        "SELECT e.payload FROM task_events e JOIN tasks t ON t.current_run_id=e.run_id
        WHERE t.id=? AND e.task_id=t.id AND e.kind=? ORDER BY e.id DESC LIMIT 1",
        [id, kind],
        |r| {
            let p = super::kanban_db::text(r, "payload")?;
            Ok(serde_json::from_str::<Value>(&p)
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({})))
        },
    )
    .optional()
}
fn latest(db: &Connection, id: &str, kind: &str) -> Result<Option<Value>> {
    Ok(event(db, id, kind)?.filter(|v| v.as_object().is_some_and(|o| !o.is_empty())))
}
fn admission(host: &dyn RecoveryHost, r: &Value) -> Option<Admission> {
    let key = |k: &str| r[k].as_str().filter(|s| !s.is_empty());
    host.admission(key("db")?, key("session_id")?, key("request_id")?)
}
fn pid(v: &Value) -> Option<i64> {
    int(v).filter(|&p| p > 0)
}
pub fn owner_reclaim_paused(db: &Connection, id: &str, host: &dyn RecoveryHost) -> Result<bool> {
    let Some(r) = event(db, id, "owner_admitted")? else {
        return Ok(false);
    };
    let Some(a) = admission(host, &r) else {
        return Ok(true);
    };
    match a.status.as_str() {
        "terminal" => return Ok(a.outcome.as_deref() == Some("interrupted")),
        "queued" | "unknown" => return Ok(true),
        _ => {}
    }
    let recorded: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND worker_pid IS NOT NULL)",
        [id],
        |r| r.get(0),
    )?;
    let Some(p) = pid(&r["pid"]) else {
        return Ok(true);
    };
    Ok(!recorded || !matches!(host.process(p),Process::Live(v) if !v.is_null()&&v==r["birth"]))
}
pub fn bound_interpreter_gone(db: &Connection, id: &str, host: &dyn RecoveryHost) -> Result<bool> {
    let Some(b) = latest(db, id, "worker_bound")? else {
        return Ok(false);
    };
    Ok(
        pid(&b["pid"])
            .is_some_and(|p| host.worker_alive(p, birth(&b["started_at"])) == Some(false)),
    )
}
fn owner_process_gone(host: &dyn RecoveryHost, r: &Value) -> bool {
    let Some(p) = pid(&r["pid"]) else {
        return false;
    };
    match host.process(p) {
        Process::Gone => true,
        Process::Live(b) => !b.is_null() && !r["birth"].is_null() && b != r["birth"],
        Process::Unknown => false,
    }
}
pub fn owner_attempt_provably_over(
    db: &Connection,
    id: &str,
    host: &dyn RecoveryHost,
    now: i64,
) -> Result<bool> {
    if latest(db, id, "worker_bound")?.is_some() {
        return Ok(false);
    }
    let Some(r) = event(db, id, "owner_admitted")? else {
        return Ok(false);
    };
    let row=db.query_row("SELECT claim_lock,claim_expires,worker_pid,worker_started_at,last_heartbeat_at FROM tasks WHERE id=?",[id],|row|{
        let read=|k:&str|super::kanban_db::text(row,k);
        Ok((read("claim_lock")?,read("claim_expires")?,read("worker_pid")?,read("worker_started_at")?,read("last_heartbeat_at")?))
    }).optional()?;
    let Some((lock, expires, worker, started, heartbeat)) = row else {
        return Ok(false);
    };
    if host.host_prefix().is_empty() || !lock.starts_with(host.host_prefix()) {
        return Ok(false);
    }
    let mut recorded = false;
    if !worker.is_empty() {
        let Some(p) = pid(&Value::String(worker)) else {
            return Ok(false);
        };
        let fingerprint = (!started.is_empty())
            .then(|| serde_json::from_str::<Value>(&started).unwrap_or(Value::String(started)));
        if host.worker_alive(p, fingerprint.as_ref()) != Some(false) {
            return Ok(false);
        }
        recorded = true;
    }
    if let Some(spawn) = latest(db, id, "spawned")? {
        if !spawn["pid"].is_null() {
            let Some(p) = pid(&spawn["pid"]) else {
                return Ok(false);
            };
            if host.worker_alive(p, birth(&spawn["started_at"])) != Some(false) {
                return Ok(false);
            }
            recorded = true;
        }
    }
    let settled = admission(host, &r).is_some_and(|a| a.status == "terminal");
    if settled && recorded {
        return Ok(true);
    }
    if epoch(&expires).is_none_or(|t| t >= now)
        || epoch(&heartbeat).is_some_and(|t| now.saturating_sub(t) <= STALE_SECONDS)
    {
        return Ok(false);
    }
    Ok(settled || recorded && owner_process_gone(host, &r))
}
pub fn owner_attempt_note(
    db: &Connection,
    id: &str,
    host: &dyn RecoveryHost,
    lost: Option<&Value>,
) -> Result<String> {
    let fallback = if lost.is_none() {
        latest(db, id, "worker_lost")?
    } else {
        None
    };
    if let Some(s) = lost
        .or(fallback.as_ref())
        .and_then(|v| v["reason"].as_str())
        .filter(|s| !s.is_empty())
    {
        return Ok(format!(
            "managed worker lost: {}",
            s.chars().take(80).collect::<String>()
        ));
    }
    if let Some(a) = event(db, id, "owner_admitted")?
        .as_ref()
        .and_then(|r| admission(host, r))
        .filter(|a| a.status == "terminal")
    {
        return Ok(format!(
            "owner admission settled {}",
            a.outcome
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("terminal")
        ));
    }
    Ok(String::new())
}
pub fn reclaim_error(
    db: &Connection,
    id: &str,
    host: &dyn RecoveryHost,
    lock: &str,
) -> Result<String> {
    let note = owner_attempt_note(db, id, host, None)?;
    Ok(if note.is_empty() {
        format!("stale_lock={lock}")
    } else {
        format!("stale_lock={lock} [{note}]")
    })
}
pub fn apply_attempt_note(
    db: &Connection,
    id: &str,
    host: &dyn RecoveryHost,
    pid: i64,
    dead: &mut DeadWorker,
) -> Result<()> {
    let lost = latest(db, id, "worker_lost")?;
    let note = owner_attempt_note(db, id, host, lost.as_ref())?;
    if note.is_empty() {
        return Ok(());
    }
    if !dead.event_payload.is_object() {
        dead.event_payload = json!({});
    }
    dead.event_payload["attempt_note"] = json!(note);
    if let Some(lost) = lost {
        dead.event_payload["worker_lost"] = lost;
        if dead.protocol_violation {
            dead.protocol_violation = false;
            if let Some(m) = dead.event_payload.as_object_mut() {
                m.remove("protocol_violation");
            }
            dead.event_payload["exit_kind"] = json!(dead.kind);
            dead.event_kind = "crashed".into();
            dead.error_text = format!(
                "pid {pid} exited cleanly after its managed worker was lost.{}",
                dead.error_text
                    .strip_prefix(PROTOCOL)
                    .unwrap_or(&dead.error_text)
            );
        }
    }
    let pos = dead
        .error_text
        .find(OUTPUT)
        .unwrap_or(dead.error_text.len());
    dead.error_text.insert_str(pos, &format!(" [{note}]"));
    Ok(())
}
/// Consume this decision inside the same board transaction as a guarded reclaim.
pub fn owner_reclaim_blocked(
    db: &Connection,
    id: &str,
    host: &dyn RecoveryHost,
    now: i64,
    crash_sweep: bool,
) -> Result<bool> {
    if !owner_reclaim_paused(db, id, host)? || crash_sweep && bound_interpreter_gone(db, id, host)?
    {
        return Ok(false);
    }
    Ok(!owner_attempt_provably_over(db, id, host, now)?)
}
pub fn owner_reclaim_blocked_after_kill(
    db: &Connection,
    id: &str,
    host: &dyn RecoveryHost,
    now: i64,
    signalled: bool,
) -> Result<bool> {
    owner_reclaim_blocked(db, id, host, now, signalled)
}
pub fn managed_run_exit_code(
    db: &Connection,
    id: &str,
    worker_pid: i64,
    claim_lock: &str,
) -> Result<Option<i64>> {
    let Some(result) = latest(db, id, "worker_result")? else {
        return Ok(None);
    };
    if claim_lock.is_empty() || result["claim_lock"] != claim_lock {
        return Ok(None);
    }
    let Some(p) = pid(&result["pid"]) else {
        return Ok(None);
    };
    if p != worker_pid
        && !latest(db, id, "worker_bound")?
            .is_some_and(|b| b["claim_lock"] == claim_lock && pid(&b["pid"]) == Some(p))
    {
        return Ok(None);
    }
    Ok(result["exit_code"].as_i64())
}
crate::native::inputs::fields! {
    Payload {
        pid,
        started_at,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        claim_lock,
        exit_code,
        pid,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        birth,
    }
}

crate::native::inputs::required! {
    Marker {
        payload,
    }
    Receipt {
        birth,
        db,
        pid,
        request_id,
        session_id,
    }
    Row {
        claim_expires,
        claim_lock,
        last_heartbeat_at,
        payload,
        worker_pid,
    }
    TaskRow {
        worker_pid,
        worker_started_at,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Bound {
        claim_lock,
        pid,
        started_at,
    }
    Lost {
        reason || "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Host;
    impl RecoveryHost for Host {
        fn host_prefix(&self) -> &str {
            "local:"
        }
        fn admission(&self, _: &str, _: &str, _: &str) -> Option<Admission> {
            None
        }
        fn process(&self, _: i64) -> Process {
            Process::Gone
        }
        fn worker_alive(&self, _: i64, _: Option<&Value>) -> Option<bool> {
            Some(false)
        }
    }
    #[test]
    fn recovery_fences() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)?;
        db.execute_batch("INSERT INTO tasks(id,title,status,created_at,current_run_id,claim_lock,claim_expires,worker_pid,last_heartbeat_at) VALUES('t','x','running',0,3,'local:x',1,4,2)")?;
        let add = |kind: &str, v: Value, run: i64| {
            super::super::kanban_db::append_event(&db, "t", kind, Some(v), Some(run), 0)
        };
        add("owner_admitted", json!({"pid":42}), 2)?;
        assert!(!owner_reclaim_paused(&db, "t", &Host)?);
        add("owner_admitted", json!({"pid":42}), 3)?;
        assert!(owner_reclaim_blocked(&db, "t", &Host, 3602, false)?);
        assert!(!owner_reclaim_blocked(&db, "t", &Host, 3603, false)?);
        add("worker_bound", json!({"pid":5,"claim_lock":"local:x"}), 3)?;
        assert!(owner_reclaim_blocked(&db, "t", &Host, 3603, false)?);
        assert!(!owner_reclaim_blocked(&db, "t", &Host, 3603, true)?);
        add(
            "worker_result",
            json!({"pid":5,"claim_lock":"local:x","exit_code":0}),
            3,
        )?;
        assert_eq!(managed_run_exit_code(&db, "t", 4, "local:x")?, Some(0));
        assert_eq!(managed_run_exit_code(&db, "t", 4, "foreign")?, None);
        Ok(())
    }
}
