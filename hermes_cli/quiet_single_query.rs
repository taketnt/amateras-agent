//! Turn reports and completion handling for an explicitly owned local session.
use crate::agent::notification_presentation::diagnostic_process_event;
use crate::approval::context::ApprovalContext;
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

pub const KANBAN_WORKER_EXIT_TRAILER: &str = "[kanban-worker-exit] rc=";
pub const TURN_REPORT_FILE_ENV: &str = "AMATERAS_QUIET_TURN_REPORT_FILE";
pub const REPORTED_TURN_EXIT_GRACE_SECONDS: u64 = 2;
pub const MAX_QUIET_NOTIFY_ROUNDS: usize = 8;

pub fn take_turn_report_path(env: &mut BTreeMap<String, String>) -> Option<String> {
    env.remove(TURN_REPORT_FILE_ENV).filter(|v| !v.is_empty())
}

pub fn write_turn_report(path: &Path, exit_code: i32, error: &str, reply: &str) -> io::Result<()> {
    let record =
        json!({"pid":std::process::id(),"exit_code":exit_code,"error":error,"reply":reply});
    let options = WriteOptions {
        mode: Some(0o600),
        ..Default::default()
    };
    atomic_json_write_with(path, &record, &options, false, false)
}

pub fn read_turn_report(path: &Path, pid: u32) -> Option<Value> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let code = value["exit_code"].as_i64()?;
    (value["pid"] == pid && i32::try_from(code).is_ok()).then_some(value)
}

#[derive(Debug, PartialEq)]
pub struct Output {
    pub code: i32,
    pub out: String,
    pub err: String,
}

/// The caller owns an already running, authorized process and drains both pipes.
pub trait ReportedTurn {
    fn pid(&self) -> u32;
    fn wait(&mut self, budget: Duration) -> io::Result<Option<Output>>;
    fn cancel_and_drain(&mut self, budget: Duration) -> io::Result<()>;
}

pub fn run_reported_turn(
    turn: &mut impl ReportedTurn,
    path: &Path,
    timeout: Duration,
    grace: Option<Duration>,
) -> io::Result<Output> {
    let start = Instant::now();
    let pid = turn.pid();
    let mut report = None;
    loop {
        let remaining = timeout.saturating_sub(start.elapsed());
        let delay = if report.is_some() {
            grace.unwrap_or(Duration::from_millis(250))
        } else {
            Duration::from_millis(250)
        };
        if let Some(output) = turn.wait(delay.min(remaining))? {
            return Ok(output);
        }
        if report.is_some() && grace.is_some() {
            break;
        }
        report = read_turn_report(path, pid).or(report);
        if start.elapsed() >= timeout {
            if report.is_none() {
                turn.cancel_and_drain(Duration::from_secs(5))?;
                report = read_turn_report(path, pid);
            }
            break;
        }
    }
    let row = report.ok_or(io::ErrorKind::TimedOut)?;
    Ok(Output {
        code: row["exit_code"].as_i64().unwrap_or(1) as i32,
        out: row["reply"].as_str().unwrap_or_default().to_owned(),
        err: row["error"].as_str().unwrap_or_default().to_owned(),
    })
}

pub fn bind_quiet_session_key(session_id: &str) -> ApprovalContext {
    ApprovalContext {
        session_key: if session_id.is_empty() {
            "default"
        } else {
            session_id
        }
        .into(),
        session_id: session_id.to_owned(),
        platform: "cli".into(),
        single_query: true,
        ..Default::default()
    }
}

#[derive(Default)]
pub struct ClaimedBatch {
    pub timed_out: bool,
    pub events: Vec<(Value, String)>,
}

/// Only the host can claim and acknowledge events for this session. No wake
/// occurs without an explicitly supplied callback.
pub fn continue_quiet_notify_completions<T>(
    session_id: &str,
    budget: Duration,
    warnings: bool,
    mut drain_owned: impl FnMut(&str, Duration) -> ClaimedBatch,
    mut handle: impl FnMut(&str) -> T,
) -> Option<T> {
    let start = Instant::now();
    let mut last = None;
    for _ in 0..MAX_QUIET_NOTIFY_ROUNDS {
        let batch = drain_owned(session_id, budget.saturating_sub(start.elapsed()));
        let mut muted = !warnings;
        let mut parts = Vec::new();
        for (event, text) in batch.events {
            if !text.is_empty() {
                muted &= diagnostic_process_event(&event);
                parts.push(text);
            }
        }
        if parts.is_empty() {
            break;
        }
        let result = handle(&parts.join("\n\n"));
        if !muted {
            last = Some(result);
        }
        if batch.timed_out {
            break;
        }
    }
    last
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pid,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Report {
        error || "",
        reply || "",
    }
}

crate::native::inputs::required! {
    Report {
        exit_code,
    }
    Streams {
        out,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Streams {
        err => "",
        out => "",
    }
    Wait {
        timed_out,
    }
}

crate::native::inputs::checks! {
    Wait {
        has_timed_out ["timed_out"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_batch_delivered_even_on_timeout() {
        let mut count = 0;
        let result = continue_quiet_notify_completions(
            "abc",
            Duration::ZERO,
            true,
            |id, wait| {
                assert_eq!(id, "abc");
                assert!(wait.is_zero());
                count += 1;
                ClaimedBatch {
                    timed_out: true,
                    events: vec![(json!({}), "done".into())],
                }
            },
            str::to_owned,
        );
        assert_eq!(result.as_deref(), Some("done"));
        assert_eq!(count, 1);
    }

    #[test]
    fn report_is_bound_to_originating_pid() {
        let path = std::env::temp_dir().join(format!(
            "amateras-turn-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&path).unwrap();
        let file = path.join("report.json");
        write_turn_report(&file, 2, "failed", "").unwrap();
        assert!(read_turn_report(&file, 0).is_none());
        assert_eq!(
            read_turn_report(&file, std::process::id()).unwrap()["exit_code"],
            2
        );
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(path).unwrap();
    }
}
