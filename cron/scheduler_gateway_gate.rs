//! A headless tick must never start a gateway. Refused jobs remain due.
use super::{
    job_definition::JobStore,
    jobs_normalize::truthy,
    jobs_time::{now_epoch, utc_iso},
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, time::Duration};

pub const GATEWAY_DOWN_HINT:&str="The gateway is not running. Agent jobs will run on the next tick once it is ready. Start it with 'amateras gateway start' or 'amateras gateway install' for a service.";
pub const HEADLESS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
pub struct Observation {
    pub state: String,
    pub reason_code: Option<String>,
}
pub fn gateway_unavailable(
    home: &Path,
    remote: Option<&str>,
    probe: impl FnOnce(&Path, Duration) -> Observation,
) -> Option<String> {
    if remote.is_some_and(|s| !s.trim().is_empty()) {
        return None;
    }
    let observed = probe(home, HEADLESS_PROBE_TIMEOUT);
    match observed.state.as_str() {
        "ready" => None,
        "absent" => Some(GATEWAY_DOWN_HINT.into()),
        state => {
            let detail = observed
                .reason_code
                .filter(|s| !s.is_empty())
                .map(|s| format!(" ({s})"))
                .unwrap_or_default();
            Some(format!("The gateway is {state}{detail}. Agent jobs will run on the next tick once it is ready. Check with 'amateras gateway status'."))
        }
    }
}

fn mark_refused(jobs: &mut [Value], ids: &HashSet<&str>, detail: &str, at: &str) {
    let detail = detail.chars().take(500).collect::<String>();
    for job in jobs {
        if !job["id"].as_str().is_some_and(|id| ids.contains(id)) {
            continue;
        }
        job["last_fire_error"] = json!({"at":at,"detail":detail});
        if let Some(row) = job.as_object_mut() {
            row.remove("pending_slot");
            if let Some(claim) = row.get_mut("run_claim") {
                *claim = Value::Null;
            }
        }
    }
}

pub fn refuse_agent_jobs_without_gateway(
    due_jobs: Vec<Value>,
    home: &Path,
    store: &impl JobStore,
    probe: impl FnOnce(&Path, Duration) -> Observation,
) -> Result<Vec<Value>, String> {
    let ids: HashSet<&str> = due_jobs
        .iter()
        .filter(|job| !truthy(&job["no_agent"]))
        .map(|job| job["id"].as_str().ok_or("missing job id"))
        .collect::<Result<_, _>>()?;
    if ids.is_empty() {
        return Ok(due_jobs);
    }
    let remote = std::env::var("AMATERAS_TUI_GATEWAY_URL").ok();
    let Some(hint) = gateway_unavailable(home, remote.as_deref(), probe) else {
        return Ok(due_jobs);
    };
    {
        let _guard = store.lock_jobs(None)?;
        let mut jobs = store.load_jobs()?;
        mark_refused(
            &mut jobs,
            &ids,
            &format!("Skipped: {hint}"),
            &utc_iso(now_epoch()),
        );
        store.save_jobs(&jobs)?;
    }
    eprintln!(
        "Cron tick for {home:?} skipped {} agent job(s). {hint}",
        ids.len()
    );
    Ok(due_jobs
        .into_iter()
        .filter(|job| truthy(&job["no_agent"]))
        .collect())
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        no_agent,
        run_claim,
    }
}

pub const HEADLESS_PROBE_TIMEOUT_S: f64 = 5.0;

crate::native::inputs::required! {
    Job {
        id,
    }
}

crate::native::inputs::edits! {
    Job {
        pop_pending_slot remove ["pending_slot"] => null,
    }
}

crate::native::inputs::assign! {
    Job {
        set_last_fire_error ["last_fire_error"],
        set_run_claim ["run_claim"] => null,
    }
}

crate::native::inputs::checks! {
    Job {
        run_claim_is_not_null ["run_claim"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_never_probes_local_and_nonready_defers() {
        assert!(gateway_unavailable(
            Path::new("."),
            Some("wss://example.invalid"),
            |_, _| panic!()
        )
        .is_none());
        let hint = gateway_unavailable(Path::new("."), None, |_, timeout| {
            assert_eq!(timeout.as_secs(), 5);
            Observation {
                state: "starting".into(),
                reason_code: Some("boot".into()),
            }
        });
        assert!(hint.unwrap().contains("starting (boot)"));
    }
    #[test]
    fn refusal_clears_dispatch_markers_without_advancing_schedule() {
        let mut jobs = [
            json!({"id":"a","next_run_at":"due","run_claim":{},"pending_slot":{}}),
            json!({"id":"s","no_agent":true}),
        ];
        mark_refused(&mut jobs, &HashSet::from(["a"]), &"界".repeat(550), "now");
        assert_eq!(jobs[0]["next_run_at"], "due");
        assert_eq!(
            jobs[0]["last_fire_error"]["detail"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            500
        );
        assert!(jobs[0].get("pending_slot").is_none());
        assert!(jobs[0]["run_claim"].is_null());
        assert!(jobs[1].get("last_fire_error").is_none());
    }
}
