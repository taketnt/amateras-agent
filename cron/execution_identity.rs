//! Synchronous worker scope. Delegated children do not inherit the binding.
use super::executions::Execution;
use serde_json::Value;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, PartialEq)]
pub struct CronExecution {
    pub job_id: String,
    pub job_name: String,
    pub execution_id: String,
    pub source: String,
    pub scheduled_instant: Option<String>,
    pub started_at: Option<String>,
    pub profile: String,
}
struct Bound {
    execution: CronExecution,
    delivery_job: Value,
    home: PathBuf,
}
thread_local! {static CURRENT:RefCell<Option<Bound>>=const{RefCell::new(None)};}
struct Restore(Option<Bound>);
impl Drop for Restore {
    fn drop(&mut self) {
        CURRENT.replace(self.0.take());
    }
}
pub fn with_cron_execution<R>(
    home: &Path,
    profile: &str,
    job: &Value,
    record: &Execution,
    run: impl FnOnce() -> R,
) -> R {
    let execution = CronExecution {
        job_id: record.job_id.clone(),
        job_name: job["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&record.job_id)
            .into(),
        execution_id: record.id.clone(),
        source: record.source.clone(),
        scheduled_instant: record.scheduled_instant.clone(),
        started_at: record.started_at.clone(),
        profile: if profile.is_empty() {
            "default"
        } else {
            profile
        }
        .into(),
    };
    let _guard = Restore(CURRENT.replace(Some(Bound {
        execution,
        delivery_job: super::scheduler_delivery::snapshot_delivery_job(job),
        home: resolved(home),
    })));
    run()
}
/// One profile home can be spelled through symlinks, such as macOS `/var`.
fn resolved(home: &Path) -> PathBuf {
    home.canonicalize().unwrap_or_else(|_| home.to_owned())
}
fn current<R>(home: &Path, delegated: bool, get: impl FnOnce(&Bound) -> R) -> Option<R> {
    let home = resolved(home);
    CURRENT.with_borrow(|v| v.as_ref().filter(|b| !delegated && b.home == home).map(get))
}
pub fn current_cron_execution(home: &Path, delegated: bool) -> Option<CronExecution> {
    current(home, delegated, |b| b.execution.clone())
}
pub fn current_cron_execution_job(home: &Path, delegated: bool) -> Option<Value> {
    current(home, delegated, |b| b.delivery_job.clone())
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    CronExecution {
        job_id,
        job_name,
        execution_id,
        source,
        scheduled_instant,
        started_at,
        profile,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        name,
    }
    Record {
        scheduled_instant,
        source || "",
        started_at,
    }
}

crate::native::inputs::required! {
    Job {
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scopes_are_nested_and_do_not_cross_profiles() {
        let mut l = super::super::executions::Ledger::from_connection(
            rusqlite::Connection::open_in_memory().unwrap(),
        )
        .unwrap();
        let r = l.create_execution("a", "direct", None).unwrap();
        let a = Path::new("/a");
        let b = Path::new("/b");
        with_cron_execution(
            a,
            "",
            &serde_json::json!({"id":"a","name":"A","prompt":"private"}),
            &r,
            || {
                assert_eq!(
                    current_cron_execution_job(a, false).unwrap(),
                    serde_json::json!({"id":"a","name":"A"})
                );
                assert!(current_cron_execution(a, true).is_none());
                assert!(current_cron_execution(b, false).is_none());
                with_cron_execution(b, "b", &Value::Null, &r, || {
                    assert!(current_cron_execution(a, false).is_none())
                });
                assert_eq!(current_cron_execution(a, false).unwrap().profile, "default");
            },
        );
        assert!(current_cron_execution(a, false).is_none());
    }
}
