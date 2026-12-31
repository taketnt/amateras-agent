//! Read-only dock snapshots. Fetching the process log via read_log would
//! also consume pending completion notices and is not suitable for repainting.
use crate::{
    terminal_backends::process_registry::{ProcessHost, ProcessRegistry, RegistryResult},
    tools::process_registry_access::Caller,
};
use serde_json::{json, Value};
use std::cmp::Reverse;

pub const RETAIN_SECONDS: f64 = 60.0;
pub const STARTING_GRACE_SECONDS: u64 = 10;

fn printable(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn compact(input: &str) -> String {
    input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| printable(*c))
        .collect()
}

pub fn last_output_line(buffer: &str) -> String {
    buffer
        .rsplit(['\n', '\r'])
        .map(compact)
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

pub fn process_status(entry: &Value) -> &'static str {
    if entry["status"] != "exited" {
        return "running";
    }
    match entry["completion_reason"].as_str() {
        Some("killed") => "killed",
        Some("lost") => "lost",
        _ if entry["exit_code"].as_i64().unwrap_or_default() != 0 => "failed",
        _ => "done",
    }
}

pub struct Snapshot {
    pub started_at: f64,
    pub exited_at: Option<f64>,
    pub output: String,
}

/// The host supplies exit times and display-safe text for permitted rows only.
/// A missing snapshot means the process is no longer visible.
pub fn process_rows<H: ProcessHost>(
    registry: &mut ProcessRegistry<H>,
    caller: &Caller,
    now: f64,
    mut snapshot: impl FnMut(&Value) -> Option<Snapshot>,
) -> RegistryResult<Vec<Value>> {
    let entries = registry.list_sessions(caller)?;
    let mut rows = Vec::new();
    for entry in entries {
        let Some(proc) = snapshot(&entry) else {
            continue;
        };
        if let Some(row) = process_row(&entry, &proc, now) {
            rows.push(row);
        }
    }
    rows.sort_by_key(|r| {
        let running = r["status"] == "running";
        let elapsed = r["elapsed"].as_u64().unwrap_or_default();
        let age = r["since_exit"].as_u64().unwrap_or_default();
        (!running, Reverse(if running { elapsed } else { 0 }), age)
    });
    Ok(rows)
}

pub fn process_row(entry: &Value, snapshot: &Snapshot, now: f64) -> Option<Value> {
    let id = entry["session_id"].as_str()?;
    let status = process_status(entry);
    let (end, age) = if status == "running" {
        (now, 0)
    } else {
        let exit = snapshot.exited_at?;
        if now - exit > RETAIN_SECONDS {
            return None;
        }
        (exit, (now - exit) as u64)
    };
    let mut command = compact(entry["command"].as_str().unwrap_or_default());
    if command.is_empty() {
        command = "Process".into();
    }
    Some(json!({
        "kind":"process","key":id,"id":id,"command":command,"status":status,
        "exit_code":entry["exit_code"],"elapsed":(end-snapshot.started_at) as u64,
        "since_exit":age,"detail":last_output_line(&snapshot.output)
    }))
}

pub fn process_activity(row: &Value) -> String {
    let status = row["status"].as_str().unwrap_or_default();
    let elapsed = row["elapsed"].as_u64().unwrap_or_default();
    if status == "running" {
        let detail = row["detail"].as_str().unwrap_or_default();
        let state = if !detail.is_empty() {
            format!("last output: {detail}")
        } else if elapsed < STARTING_GRACE_SECONDS {
            "starting".into()
        } else {
            "running".into()
        };
        return format!("{elapsed}s · {state}");
    }
    let verdict = match status {
        "killed" | "lost" => status.to_string(),
        _ => format!("exit code {}", row["exit_code"]),
    };
    format!("{verdict} · {}s ago", row["since_exit"])
}

pub fn process_glyph(row: &Value) -> &'static str {
    match row["status"].as_str() {
        Some("running") => "⚙",
        Some("done") => "✔",
        Some("failed" | "killed") => "✘",
        _ => "?",
    }
}

pub fn process_tail(output: Option<&str>) -> String {
    let Some(text) = output else {
        return "Process no longer available".into();
    };
    let start = text.char_indices().rev().nth(32767).map_or(0, |(i, _)| i);
    let visible: String = text[start..]
        .chars()
        .filter(|c| printable(*c) || matches!(*c, '\n' | '\t'))
        .collect();
    if visible.is_empty() {
        "No output".into()
    } else {
        visible
    }
}

pub fn kill<H: ProcessHost>(
    registry: &mut ProcessRegistry<H>,
    caller: &Caller,
    id: &str,
) -> RegistryResult<()> {
    registry.kill_process(caller, id)
}

pub fn lookup_verdict_keys(key: &str) -> Option<&'static str> {
    match key {
        "done" | "failed" => Some("cli.dock.exit_code"),
        "killed" => Some("cli.dock.verdict_killed"),
        "lost" => Some("cli.dock.verdict_lost"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_and_startup_boundaries() {
        let snapshot = Snapshot {
            started_at: 10.0,
            exited_at: Some(30.0),
            output: String::new(),
        };
        let mut entry = json!({"session_id":"p","status":"running"});
        let row = |now| process_row(&entry, &snapshot, now).unwrap();
        assert_eq!(process_activity(&row(19.9)), "9s · starting");
        assert_eq!(process_activity(&row(20.0)), "10s · running");
        entry["status"] = json!("exited");
        entry["exit_code"] = json!(1);
        let finished = process_row(&entry, &snapshot, 90.0).unwrap();
        assert_eq!(finished["status"], "failed");
        assert_eq!(finished["elapsed"], 20);
        assert!(process_row(&entry, &snapshot, 90.01).is_none());
        entry["completion_reason"] = json!("lost");
        assert_eq!(process_status(&entry), "lost");
    }

    #[test]
    fn tail_is_unicode_bounded_and_control_free() {
        assert_eq!(last_output_line("first\n a  b \n\n"), "a b");
        assert_eq!(process_tail(Some("x\x1b\ty")), "x\ty");
        let repeated = "字".repeat(32769);
        assert_eq!(process_tail(Some(&repeated)).chars().count(), 32768);
    }
}
