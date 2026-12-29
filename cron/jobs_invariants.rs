//! Invariants shared by scheduled job creation and editing.
use super::jobs_time::{normalize_grace_minutes, normalize_timezone};
use serde_json::Value;
use std::path::Path;

pub const NO_AGENT_WITHOUT_SCRIPT_ERROR:&str="no_agent=True requires a script — with no agent and no script there is nothing for the job to run.";
pub const SCRIPT_IS_COMMAND_LINE_ERROR:&str="script must name a file under {scripts_dir} (e.g. 'watchdog.sh'), not a shell command line: {script!r} has no such file. Write the command into a script there and pass its filename.";

pub fn script_is_command_line(script: &str, scripts_dir: &Path) -> bool {
    let raw = script.trim();
    if !raw.chars().any(char::is_whitespace) {
        return false;
    }
    let Ok(root) = scripts_dir.canonicalize() else {
        return true;
    };
    !root
        .join(raw)
        .canonicalize()
        .is_ok_and(|path| path.starts_with(&root) && path.is_file())
}

pub fn validate_job_mode_invariants(
    monitor_script: Option<&str>,
    monitor_url: Option<&str>,
    no_agent: bool,
    script: Option<&str>,
    scripts_dir: &Path,
) -> Result<(), String> {
    let monitor_script = monitor_script.is_some_and(|s| !s.is_empty());
    let monitor_url = monitor_url.is_some_and(|s| !s.is_empty());
    if monitor_script && monitor_url {
        return Err("monitor_script and monitor_url are mutually exclusive — a job can only have one monitor source.".into());
    }
    if (monitor_script || monitor_url) && no_agent {
        return Err("monitor_script/monitor_url cannot be combined with no_agent=True — the whole point of a monitor job is to suppress or wake the AGENT based on source changes. Use a plain no_agent script job instead.".into());
    }
    if no_agent && script.unwrap_or_default().is_empty() {
        return Err(NO_AGENT_WITHOUT_SCRIPT_ERROR.into());
    }
    if let Some(script) = script.filter(|s| script_is_command_line(s, scripts_dir)) {
        return Err(SCRIPT_IS_COMMAND_LINE_ERROR
            .replace("{scripts_dir}", &format!("{}/", scripts_dir.display()))
            .replace("{script!r}", &format!("'{script}'")));
    }
    Ok(())
}
pub fn validate_pause_options(paused: &Value, reason: &Value) -> Result<(), &'static str> {
    let Some(paused) = paused.as_bool() else {
        return Err("paused must be a boolean.");
    };
    if !reason.is_null() {
        if !reason.is_string() {
            return Err("paused_reason must be a string.");
        }
        if !paused {
            return Err("paused_reason requires paused=True.");
        }
    }
    Ok(())
}
pub fn validate_schedule_knobs(
    schedule: &Value,
    timezone: &Value,
    grace: &Value,
) -> Result<(), String> {
    normalize_timezone(timezone)?;
    if normalize_grace_minutes(grace)?.is_some() && schedule["kind"] != "cron" {
        let kind = schedule["kind"]
            .as_str()
            .map(|s| format!("'{s}'"))
            .unwrap_or_else(|| "None".into());
        return Err(format!("grace_minutes only applies to cron schedules (a fixed wall clock that can be missed); this job's schedule kind is {kind}."));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_invalid_combinations() {
        let dir = Path::new(".");
        assert!(validate_job_mode_invariants(Some("m"), Some("u"), false, None, dir).is_err());
        assert!(validate_job_mode_invariants(Some("m"), None, true, Some("s"), dir).is_err());
        assert!(validate_job_mode_invariants(None, None, true, None, dir).is_err());
        assert!(validate_job_mode_invariants(None, None, true, Some("echo hello"), dir).is_err());
        assert!(validate_job_mode_invariants(None, None, true, Some("missing.sh"), dir).is_ok());
        assert!(validate_pause_options(&json!(false), &json!("")).is_err());
        assert!(validate_pause_options(&json!("true"), &Value::Null).is_err());
        assert!(validate_schedule_knobs(&json!({"kind":"once"}), &Value::Null, &json!(0)).is_err());
        assert!(validate_schedule_knobs(&json!({"kind":"cron"}), &Value::Null, &json!(0)).is_ok());
    }
}
