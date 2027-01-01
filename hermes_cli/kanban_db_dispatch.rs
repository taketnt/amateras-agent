//! Worker bookkeeping for an authorized dispatcher. No process is spawned or signalled.
use super::{
    kanban_db::append_event, kanban_db_connect::write_txn,
    kanban_worker_client::KANBAN_WORKER_EXIT_TRAILER,
};
use rusqlite::{params, Connection, OptionalExtension, Result};
use serde_json::json;
pub const UNVERIFIED_WORKER_FINGERPRINT: &str = "unverified";
pub const KANBAN_TERMINAL_TIMEOUT_GRACE_SECONDS: i64 = 30;
pub fn worker_terminal_timeout_env(runtime: Option<i64>, current: Option<&str>) -> Option<String> {
    let desired = (runtime.filter(|v| *v > 0)? - KANBAN_TERMINAL_TIMEOUT_GRACE_SECONDS).max(1);
    let old = current
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    (old < desired).then(|| desired.to_string())
}
pub fn exit_code_kind(code: i32) -> (&'static str, i32) {
    (
        match code {
            0 => "clean_exit",
            75 => "rate_limited",
            78 => "terminal_provider",
            _ => "nonzero_exit",
        },
        code,
    )
}
pub fn worker_log_exit_code(log: &str) -> Option<i32> {
    log.lines().rev().find_map(|s| {
        let n = s.strip_prefix(KANBAN_WORKER_EXIT_TRAILER)?.trim_end();
        if !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n.parse().ok()
    })
}
pub trait Processes {
    fn is_alive(&self, pid: u32) -> bool;
    fn fingerprint(&self, pid: u32) -> Option<String>;
    fn same_start_time(&self, pid: u32, recorded: &str) -> bool;
}
pub fn pid_recycled(table: &impl Processes, pid: u32, started: Option<&str>) -> bool {
    let Some(s) = started.filter(|_| pid > 0) else {
        return false;
    };
    if s == UNVERIFIED_WORKER_FINGERPRINT {
        return true;
    }
    if s.contains('|') {
        return table.fingerprint(pid).as_deref() != Some(s);
    }
    !table.same_start_time(pid, s)
}
pub fn worker_alive(table: &impl Processes, pid: u32, started: Option<&str>) -> bool {
    pid > 0
        && table.is_alive(pid)
        && (started == Some(UNVERIFIED_WORKER_FINGERPRINT) || !pid_recycled(table, pid, started))
}
pub fn heartbeat_worker(
    db: &mut Connection,
    id: &str,
    expected: Option<i64>,
    note: Option<&str>,
    now: i64,
) -> Result<bool> {
    write_txn(db, false, |tx| {
        let run: Option<Option<i64>> = tx
            .query_row(
                "SELECT current_run_id FROM tasks WHERE id=? AND status='running'",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(run) = run else { return Ok(false) };
        if expected.is_some() && expected != run {
            return Ok(false);
        }
        tx.execute(
            "UPDATE tasks SET last_heartbeat_at=? WHERE id=?",
            params![now, id],
        )?;
        if let Some(r) = run {
            tx.execute(
                "UPDATE task_runs SET last_heartbeat_at=? WHERE id=? AND task_id=?",
                params![now, r, id],
            )?;
        }
        append_event(
            tx,
            id,
            "heartbeat",
            note.filter(|v| !v.is_empty()).map(|s| json!({"note":s})),
            run,
            now,
        )?;
        Ok(true)
    })
}
pub struct Spawn<'a> {
    pub task: &'a str,
    pub run: Option<i64>,
    pub lock: Option<&'a str>,
    pub pid: u32,
    pub log_offset: Option<u64>,
}
pub fn set_worker_pid(
    db: &mut Connection,
    spawn: Spawn<'_>,
    table: &impl Processes,
    now: i64,
) -> Result<bool> {
    if spawn.pid == 0 {
        return Ok(false);
    }
    let started = table
        .fingerprint(spawn.pid)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| UNVERIFIED_WORKER_FINGERPRINT.into());
    write_txn(db, false, |tx| {
        let run = match spawn.run {
            Some(r) => Some(r),
            None => tx
                .query_row(
                    "SELECT current_run_id FROM tasks WHERE id=?",
                    [spawn.task],
                    |r| r.get::<_, Option<i64>>(0),
                )
                .optional()?
                .flatten(),
        };
        let changed=tx.execute("UPDATE tasks SET worker_pid=?1,worker_started_at=?2 WHERE id=?3 AND status='running' AND current_run_id IS ?4 AND worker_pid IS NULL AND (?5 IS NULL OR claim_lock=?5)",params![spawn.pid,started,spawn.task,run,spawn.lock])?==1;
        if changed {
            tx.execute(
                "UPDATE task_runs SET worker_pid=?,worker_started_at=? WHERE id=? AND task_id=?",
                params![spawn.pid, started, run, spawn.task],
            )?;
        }
        let mut p = json!({"pid":spawn.pid,"started_at":started});
        if let Some(offset) = spawn.log_offset {
            p["log_offset"] = json!(offset)
        }
        append_event(tx, spawn.task, "spawned", Some(p), run, now)?;
        Ok(changed)
    })
}
pub fn clear_failure_counter(db: &mut Connection, id: &str) -> Result<()> {
    write_txn(db, false, |tx| {
        tx.execute(
            "UPDATE tasks SET consecutive_failures=0,last_failure_error=NULL WHERE id=?",
            [id],
        )?;
        Ok(())
    })
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_BIN", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
        Input::new("PATHEXT", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        max_spawn,
        max_in_progress,
        max_in_progress_per_profile,
        default_assignee,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct DispatchResult {
        reclaimed: i64 => 0,
        promoted: i64 => 0,
        reconciled_orphans: Vec<String> => [],
        reaped_terminal_workers: Vec<String> => [],
        spawned: Vec<(String, String, String)> => [],
        skipped_unassigned: Vec<String> => [],
        auto_assigned_default: Vec<String> => [],
        skipped_nonspawnable: Vec<String> => [],
        skipped_per_profile_capped: Vec<(String, String, i64)> => [],
        crashed: Vec<String> => [],
        auto_blocked: Vec<String> => [],
        timed_out: Vec<String> => [],
        stale: Vec<String> => [],
        respawn_guarded: Vec<(String, String)> => [],
        rate_limited: Vec<String> => [],
        skipped_locked: bool => false,
        memory_pressure: Option<String> => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct DeadWorker {
        kind: String,
        code: Option<i64>,
        error_text: String,
        event_kind: String,
        event_payload: serde_json::Map<String, serde_json::Value>,
        protocol_violation: bool => false,
        rate_limited: bool => false,
        terminal_provider: bool => false,
    }
}

pub const DEFAULT_RATE_LIMIT_COOLDOWN_SECONDS: usize = 300;
pub const TERMINAL_WORKER_REAP_GRACE_SECONDS: usize = 120;
pub const RECENT_WORKER_EXIT_TTL_SECONDS: usize = 600;
pub const RECENT_WORKER_EXITS_MAX: usize = 4096;
pub const STALE_HEARTBEAT_GAP_SECONDS: usize = 3600;
pub const PROTOCOL_VIOLATION_FAILURE_LIMIT: usize = 3;
pub const PROTOCOL_VIOLATION_SCAN_LIMIT: usize = 50;
pub const MEMORY_GUARD_MB_PER_WORKER: usize = 512;
pub const DERIVED_MAX_IN_PROGRESS_FLOOR: usize = 2;
pub const DERIVED_MAX_IN_PROGRESS_CEILING: usize = 8;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        slug,
    }
}

crate::native::inputs::required! {
    Kanban {
        dispatch_profiles,
    }
    Last {
        kind,
        payload,
    }
    Prow {
        assignee,
        n,
    }
    Row {
        active_started_at,
        assignee,
        claim_expires,
        claim_lock,
        consecutive_failures,
        current_run_id,
        error,
        id,
        last_heartbeat_at,
        max_runtime_seconds,
        metadata,
        outcome,
        status,
        task_id,
        worker_pid,
        worker_started_at,
    }
    Termination {
        terminated,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kanban {
        dispatch_profiles ["dispatch_profiles"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Termination {
        termination_attempted_or_signal_refused ["termination_attempted", "signal_refused"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        max_spawn,
    }
    Counts {
        rate_limited => 0,
        skipped_locked => 0,
    }
    Sample {
        mem_available_kib,
        mem_total_kib,
    }
    Termination {
        host_local,
        signal_refused,
        terminated,
        termination_attempted,
    }
}

crate::native::inputs::edits! {
    HookFields {
        pop_task_id remove ["task_id"],
    }
}

crate::native::inputs::assign! {
    Counts {
        set_rate_limited ["rate_limited"],
        set_skipped_locked ["skipped_locked"],
    }
    Detail {
        set_infrastructure ["infrastructure"] => true,
    }
    EventPayload {
        set_exit_code ["exit_code"],
        set_exit_kind ["exit_kind"],
    }
    Extra {
        set_sticky ["sticky"] => true,
    }
    Info {
        set_host_local ["host_local"] => true,
        set_pid_recycled ["pid_recycled"] => true,
        set_sigkill ["sigkill"] => true,
        set_signal_refused ["signal_refused"] => true,
        set_terminated ["terminated"],
        set_termination_attempted ["termination_attempted"] => true,
    }
    Payload {
        set_log_offset ["log_offset"],
        set_sticky ["sticky"] => true,
    }
}

crate::native::inputs::checks! {
    Termination {
        has_termination_attempted ["termination_attempted"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_worker_cannot_renew() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        super::super::kanban_db_connect::init_db(&mut db)?;
        db.execute_batch("INSERT INTO tasks(id,title,status,current_run_id,created_at) VALUES('x','task','running',2,1);
 INSERT INTO task_runs(id,task_id,status,started_at) VALUES(2,'x','running',1)")?;
        assert!(!heartbeat_worker(&mut db, "x", Some(1), None, 3)?);
        assert!(heartbeat_worker(
            &mut db,
            "x",
            Some(2),
            Some("progress"),
            4
        )?);
        assert_eq!(
            db.query_row(
                "SELECT last_heartbeat_at FROM task_runs WHERE id=2",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            4
        );
        assert_eq!(
            worker_log_exit_code("[kanban-worker-exit] rc=1\n[kanban-worker-exit] rc=75"),
            Some(75)
        );
        assert_eq!(worker_terminal_timeout_env(Some(120), Some("90")), None);
        Ok(())
    }
}
