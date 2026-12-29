//! Stored scheduler state and the effective operator-facing state.
use super::jobs_normalize::{truthy, value_text};
use serde_json::Value;

pub fn coerce_job_text(value: &Value, fallback: &str) -> String {
    if value.is_null() {
        fallback.to_owned()
    } else {
        value_text(value)
    }
}
pub fn has_pause_marker(job: &Value) -> bool {
    coerce_job_text(&job["state"], "").trim() == "paused" || truthy(&job["paused_at"])
}
pub fn is_job_runnable(job: &Value) -> bool {
    job.get("enabled").is_none_or(truthy) && !has_pause_marker(job)
}
pub fn effective_job_state(job: &Value) -> String {
    let stored = coerce_job_text(&job["state"], "");
    let stored = stored.trim();
    if matches!(stored, "completed" | "error") {
        return stored.into();
    }
    if !job.get("enabled").is_none_or(truthy) {
        if stored.is_empty() || has_pause_marker(job) {
            return "paused".into();
        }
    } else if stored.is_empty() || has_pause_marker(job) {
        return "scheduled".into();
    }
    stored.into()
}
pub fn is_terminal_job(job: &Value) -> bool {
    matches!(job["state"].as_str(), Some("completed" | "error"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn contradictory_pause_blocks_execution() {
        let job = json!({"enabled":true,"state":"paused"});
        assert!(!is_job_runnable(&job));
        assert_eq!(effective_job_state(&job), "scheduled");
        assert_eq!(
            effective_job_state(&json!({"enabled":false,"state":"completed"})),
            "completed"
        );
        assert_eq!(effective_job_state(&json!({"enabled":false})), "paused");
    }
}
