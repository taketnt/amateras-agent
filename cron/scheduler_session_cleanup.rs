//! Session finalization for normal, detached and suppressed cron turns.
use super::scheduler_bookkeeping::{BoundedCronSessionDb, CronSessions};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

pub fn suppressed_title(job_name: &str, job_id: &str, stamp: &str) -> String {
    let compact = job_name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect::<String>();
    let title = compact.trim();
    if title.is_empty() {
        format!("cron {job_id} · {stamp}")
    } else {
        format!("{title} · {stamp}")
    }
}

/// stamp is supplied by the profile clock in abbreviated month/day and 24-hour time.
pub fn end_suppressed_cron_session<T: CronSessions>(
    db: Option<Arc<T>>,
    job: &Value,
    job_name: &str,
    session_id: &str,
    stamp: &str,
    timeout: Duration,
) -> Result<(), String> {
    let Some(db) = db else { return Ok(()) };
    let bounded = BoundedCronSessionDb::new(db, timeout);
    bounded.end(session_id, "cron_suppressed")?;
    let title = suppressed_title(job_name, job["id"].as_str().unwrap_or_default(), stamp);
    bounded.set_title(session_id, &title)?;
    if let Some(dir) = job["workdir"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        bounded.update_cwd(session_id, dir)?;
    }
    Ok(())
}

pub trait RunCleanup {
    fn defer_to_running_worker(&mut self) -> bool;
    fn exit_scope(&mut self) -> Result<(), String>;
    fn finalize_session(&mut self);
    fn end_suppressed(&mut self);
    fn teardown_agent(&mut self, defer: bool);
}
#[derive(Clone, Copy, Default)]
pub struct CleanupContext {
    pub has_scope: bool,
    pub has_session_db: bool,
    pub has_owner_execution: bool,
    pub defer_agent_teardown: bool,
}
pub fn finish_cron_run(
    cleanup: &mut impl RunCleanup,
    context: CleanupContext,
) -> Result<(), String> {
    let deferred = cleanup.defer_to_running_worker();
    let exit = if context.has_scope {
        cleanup.exit_scope()
    } else {
        Ok(())
    };
    if !deferred {
        if context.has_session_db {
            cleanup.finalize_session()
        } else if context.has_owner_execution {
            cleanup.end_suppressed()
        }
        if context.has_scope {
            cleanup.teardown_agent(context.defer_agent_teardown)
        }
    }
    exit
}
crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        workdir || "",
    }
}

crate::native::inputs::required! {
    Job {
        id,
    }
}

crate::native::inputs::normalized! {
    Job {
        workdir_strip ["workdir"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles_are_compact_and_unicode_safe() {
        assert_eq!(
            suppressed_title("  test\n job ", "x", "Jan 02 03:04"),
            "test job · Jan 02 03:04"
        );
        assert_eq!(suppressed_title("  ", "x", "t"), "cron x · t");
        assert_eq!(
            suppressed_title(&"雪".repeat(61), "x", "t"),
            format!("{} · t", "雪".repeat(60))
        );
    }
}
