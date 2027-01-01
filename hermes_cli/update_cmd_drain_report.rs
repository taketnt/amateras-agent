//! Read-only progress for a restart waiting on live work.
use crate::gateway::{host_attach::profile_name_for_home, status::read_json_file};
use serde_json::Value;
use std::{path::Path, time::Duration};

pub const DRAIN_REPORT_INTERVAL_S: u64 = 30;

pub fn fmt_elapsed(value: &Value) -> String {
    let Some(n) = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
    else {
        return "?".into();
    };
    let seconds = n as i64;
    if seconds >= 60 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

fn line(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

pub fn cron_job_name(home: &Path, id: &str, owns: impl Fn(&Path) -> bool) -> Option<String> {
    let dir = home.join("cron");
    let path = dir.join("jobs.json");
    for item in [home, dir.as_path(), path.as_path()] {
        if item.is_symlink() || !owns(item) {
            return None;
        }
    }
    let rows = read_json_file(&path, false)?;
    let job = rows["jobs"].as_array()?.iter().find(|v| v["id"] == id)?;
    job["name"].as_str().filter(|s| !s.is_empty()).map(line)
}

pub fn describe_active_work_unit(unit: &Value, lookup: impl Fn(&str) -> Option<String>) -> String {
    let field = |k: &str, fallback: &str| {
        let value = line(unit[k].as_str().unwrap_or_default());
        if value.is_empty() {
            fallback.to_owned()
        } else {
            value
        }
    };
    let kind = field("kind", "work");
    let mut tail = unit["pid"]
        .as_u64()
        .filter(|p| *p > 0)
        .map(|p| format!(" pid {p}"))
        .unwrap_or_default();
    if !unit["elapsed_s"].is_null() {
        tail.push_str(&format!(", running {}", fmt_elapsed(&unit["elapsed_s"])));
    }
    match kind.as_str() {
        "cron" => {
            let id = field("job_id", "?");
            let name = lookup(&id)
                .map(|s| line(&s))
                .filter(|s| !s.is_empty())
                .map(|s| format!(" ({s})"))
                .unwrap_or_default();
            let place = if unit["external"] == true {
                "in external worker"
            } else {
                "in-process"
            };
            format!("cron job {id}{name} {place}{tail}")
        }
        "chat" => {
            let mut text = format!("chat turn {}{tail}", field("session", "?"));
            let mut detail = Vec::new();
            for (key, label) in [("model", "model"), ("current_tool", "tool")] {
                let value = field(key, "");
                if !value.is_empty() {
                    detail.push(format!("{label} {value}"));
                }
            }
            if !detail.is_empty() {
                text.push_str(&format!(" [{}]", detail.join(", ")));
            }
            text
        }
        "delegation" => {
            let mut text = format!(
                "background delegation {}{tail}",
                field("delegation_id", "?")
            );
            let goal = field("goal", "");
            if !goal.is_empty() {
                text.push_str(&format!(" [{goal}]"));
            }
            text
        }
        _ => {
            let session = field("session", "");
            format!(
                "{kind} run{}{tail}",
                if session.is_empty() {
                    session
                } else {
                    format!(" {session}")
                }
            )
        }
    }
}

pub fn read_active_work(home: &Path) -> Option<Vec<Value>> {
    let path = home.join("gateway_state.json");
    if path.is_symlink() {
        return None;
    }
    read_json_file(&path, false)?["active_work"]
        .as_array()
        .cloned()
}

pub fn format_drain_report(
    work: Option<&[Value]>,
    remaining_s: f64,
    home: &Path,
    lookup: impl Fn(&str) -> Option<String>,
) -> String {
    let mut lines = vec![format!("  ⏳ still waiting for idle — {:.0}s left of this wait (live work is never interrupted; past it the gateway keeps its restart pending)", remaining_s.max(0.))];
    match work {
        None => lines.push("     (gateway did not report what it is waiting on)".into()),
        Some([]) => {
            lines.push("     (no active work reported; the gateway should exit momentarily)".into())
        }
        Some(units) => {
            lines.push(format!(
                "     waiting on {} active work unit(s):",
                units.len()
            ));
            for unit in units {
                lines.push(format!(
                    "       • {}",
                    describe_active_work_unit(unit, &lookup)
                ));
            }
            if units.iter().any(|v| v["kind"] == "chat") {
                lines.push(format!("     Resume the session in profile {} to answer approval or clarification requests.",
                    line(profile_name_for_home(home))));
            }
        }
    }
    lines.join("\n")
}

pub struct DrainProgressReporter {
    pub budget: Duration,
    pub interval: Duration,
    last: Duration,
}

impl DrainProgressReporter {
    pub fn new(budget: Duration) -> Self {
        Self {
            budget,
            interval: Duration::from_secs(DRAIN_REPORT_INTERVAL_S),
            last: Duration::ZERO,
        }
    }

    pub fn tick(
        &mut self,
        elapsed: Duration,
        home: &Path,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        if elapsed.saturating_sub(self.last) < self.interval {
            return None;
        }
        self.last = elapsed;
        Some(format_drain_report(
            read_active_work(home).as_deref(),
            self.budget.saturating_sub(elapsed).as_secs_f64(),
            home,
            lookup,
        ))
    }
}

pub fn restart_left_pending(
    pid: u32,
    started: Option<u64>,
    current: Option<u64>,
    reachable: bool,
    wedged: bool,
) -> bool {
    pid > 0 && started.is_some() && started == current && reachable && !wedged
}

pub fn report_restart_left_pending(label: &str, work: &[Value], supervised: bool) -> String {
    let detail = work
        .iter()
        .map(|row| describe_active_work_unit(row, |_| None))
        .collect::<Vec<_>>()
        .join("; ");
    let next = if supervised {
        "restarts itself once idle"
    } else {
        "exits once idle; restart manually"
    };
    format!("{}: restart pending, {next}. {detail}", line(label))
        .trim_end()
        .into()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        id,
        name || "",
    }
    Record {
        active_work,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Unit {
        current_tool || "",
        delegation_id,
        elapsed_s,
        external,
        goal || "",
        job_id,
        kind || "work",
        model || "",
        pid,
    }
}

crate::native::inputs::required! {
    State {
        last,
    }
}

crate::native::inputs::assign! {
    State {
        set_last ["last"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn never_confuses_reused_pids() {
        assert!(!restart_left_pending(1, None, None, true, false));
        assert!(!restart_left_pending(1, Some(3), Some(4), true, false));
        assert!(restart_left_pending(1, Some(3), Some(3), true, false));
    }

    #[test]
    fn status_fields_stay_on_one_line() {
        let row = json!({"kind":"chat","session":"a\nb","elapsed_s":61,"current_tool":"view"});
        assert_eq!(
            describe_active_work_unit(&row, |_| None),
            "chat turn a b, running 1m01s [tool view]"
        );
    }
}
