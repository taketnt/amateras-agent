//! Adopt the gateway's claim only while holding the job's fire fence.
use super::{
    cancellation::CancelRequest,
    executions::Ledger,
    job_definition::JobStore,
    jobs_time::{now_epoch, utc_iso},
};
use serde_json::Value;

fn stamp(job: &mut Value, expected: &str, machine: &str) -> bool {
    if job["fire_claim"]["by"] != expected {
        return false;
    }
    job["fire_claim"]["at"] = utc_iso(now_epoch()).into();
    job["fire_claim"]["adopted_by"] = machine.into();
    true
}
pub fn adopt_fire_claim_owner(
    store: &impl JobStore,
    job_id: &str,
    expected: &str,
    machine: &str,
) -> Result<bool, String> {
    let _guard = store.lock_jobs(Some(job_id))?;
    let mut jobs = store.load_jobs()?;
    let Some(job) = jobs.iter_mut().find(|j| j["id"] == job_id) else {
        return Ok(false);
    };
    if !stamp(job, expected, machine) {
        return Ok(false);
    }
    store.save_jobs(&jobs)?;
    Ok(true)
}
pub fn adopt_worker_fire_claim(
    store: &impl JobStore,
    job: &Value,
    machine: &str,
    request: &CancelRequest<'_>,
    ledger: &mut Ledger,
) -> Result<bool, String> {
    let Some(expected) = job["fire_claim"]["by"].as_str().filter(|v| !v.is_empty()) else {
        return Ok(true);
    };
    if adopt_fire_claim_owner(
        store,
        job["id"].as_str().ok_or("missing job id")?,
        expected,
        machine,
    )? {
        return Ok(true);
    }
    request
        .finish_lost_execution(
            ledger,
            "Fire claim ownership lost before the worker started.",
        )
        .map_err(|e| e.to_string())?;
    Ok(false)
}
pub fn record_discarded_result(
    request: &CancelRequest<'_>,
    ledger: &mut Ledger,
    incident: impl FnOnce(&str),
) -> rusqlite::Result<()> {
    let error = "Fire claim ownership lost; stale result was discarded.";
    let record = request.finish_lost_execution(ledger, error)?;
    if record.is_none_or(|r| r.status != "cancelled") {
        incident(error)
    }
    Ok(())
}
crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        fire_claim,
    }
    Record {
        status,
    }
}

crate::native::inputs::required! {
    Job {
        id,
    }
}

crate::native::inputs::assign! {
    Claim {
        set_adopted_by ["adopted_by"],
        set_at ["at"],
    }
}

crate::native::inputs::checks! {
    Record {
        status_is_cancelled ["status"] eq => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn refuse_stale_gateway() {
        let mut j = json!({"fire_claim":{"by":"new"}});
        let before = j.clone();
        assert!(!stamp(&mut j, "old", "worker"));
        assert_eq!(j, before);
        assert!(stamp(&mut j, "new", "worker"));
        assert_eq!(j["fire_claim"]["by"], "new");
        assert_eq!(j["fire_claim"]["adopted_by"], "worker");
    }
    #[test]
    fn discard_distinguishes_explicit_cancellation() {
        let mut ledger =
            Ledger::from_connection(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        for cancelled in [true, false] {
            let id = ledger.create_execution("j", "scheduler", None).unwrap().id;
            let dir = std::env::temp_dir().join(format!("amateras-fire-{id}"));
            if cancelled {
                super::super::cancellation::request_cancel(&dir, &id, None).unwrap();
            }
            let mut notified = false;
            record_discarded_result(&CancelRequest::new(&dir, &id), &mut ledger, |_| {
                notified = true
            })
            .unwrap();
            assert_ne!(notified, cancelled);
            if cancelled {
                std::fs::remove_dir_all(dir).unwrap()
            }
        }
    }
}
