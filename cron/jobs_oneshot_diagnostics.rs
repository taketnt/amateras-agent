//! Best-effort explanations for one-shot removals, sent to the job output sink.
use serde_json::Value;
use std::io;

fn field(v: &Value, default: &str) -> String {
    match v {
        Value::Null => default.into(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
fn write(job: &Value, text: &str, save: impl FnOnce(&str, &str) -> io::Result<()>) -> bool {
    let id = job["id"].as_str().unwrap_or_default();
    if let Err(e) = save(id, text) {
        eprintln!("Could not write one-shot diagnostic for {id}: {e}");
        false
    } else {
        true
    }
}

pub fn write_wedged(
    job: &Value,
    now: &str,
    save: impl FnOnce(&str, &str) -> io::Result<()>,
) -> bool {
    if !job["last_run_at"].is_null() {
        return false;
    }
    let id = field(&job["id"], "None");
    let name = field(&job["name"], "None");
    let count = field(&job["repeat"]["completed"], "?");
    let times = field(&job["repeat"]["times"], "?");
    let at = field(&job["run_claim"]["at"], "unknown");
    let owner = field(&job["run_claim"]["by"], "unknown");
    let text=format!("# Cron job removed without producing output\n\n- job id: {id}\n- name: {name}\n- dispatch claimed: {count}/{times}\n- run claimed at: {at} by {owner}\n- removed at: {now}\n\nThe scheduler claimed this one-shot job but never recorded a completed run. A restart or interruption may have stopped it. The job was removed to prevent repeated dispatch. Recreate it to run again.\n");
    let saved = write(job, &text, save);
    if saved {
        eprintln!("Job {name} removed without a completed run. A diagnostic was saved.");
    }
    saved
}

pub fn write_missed(
    job: &Value,
    next_run: &str,
    now: &str,
    save: impl FnOnce(&str, &str) -> io::Result<()>,
) -> bool {
    let id = field(&job["id"], "None");
    let name = field(&job["name"], "None");
    let grace = super::missed_runs::ONESHOT_GRACE_SECONDS;
    let text=format!("# Cron job removed before firing (run time outside grace window)\n\n- job id: {id}\n- name: {name}\n- scheduled run time: {next_run}\n- grace window: {grace}s\n- removed at: {now}\n\nThis one-shot missed its grace window. The scheduler may have been offline, the host asleep, or the schedule edited. The job was removed without running. Recreate it or use Run to schedule it again.\n");
    write(job, &text, save)
}
crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        last_run_at,
        name,
        repeat || {},
        run_claim || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claim {
        at => "unknown",
        by => "unknown",
    }
}

crate::native::inputs::checks! {
    Job {
        last_run_at_is_not_null ["last_run_at"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn no_false_wedge_and_output_errors_are_nonfatal() {
        let done = json!({"id":"a","last_run_at":"then"});
        assert!(!write_wedged(&done, "now", |_, _| panic!()));
        assert!(!write_missed(&done, "then", "now", |id, text| {
            assert_eq!(id, "a");
            assert!(text.contains("120s"));
            Err(io::Error::other("full"))
        }));
        assert!(write_wedged(&json!({"id":"a"}), "now", |_, text| {
            assert!(text.contains("unknown by unknown"));
            Ok(())
        }));
    }
}
