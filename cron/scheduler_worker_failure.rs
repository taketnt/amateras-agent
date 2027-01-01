//! Handle an adopted worker that exited without recording a terminal result.
use super::unreachable_retry::is_retry_run;
use serde_json::{json, Value};

/// Both guards restore their previous scope when dropped.
pub trait WorkerFailureStore {
    type Claim<'a>
    where
        Self: 'a;
    type SecretScope<'a>
    where
        Self: 'a;
    fn execution(&self, id: &str) -> Result<Option<Value>, String>;
    fn claim_fence(&self, job_id: &str, owner: &str) -> Result<Option<Self::Claim<'_>>, String>;
    fn secret_scope(&self) -> Self::SecretScope<'_>;
    fn deliver_failure(&self, job: &Value, error: &str) -> Result<Option<String>, String>;
    fn mark_failed(&self, job_id: &str, error: &str, options: &Value) -> Result<(), String>;
}

pub fn record_unknown_worker_outcome(
    store: &impl WorkerFailureStore,
    job: &Value,
    error: Option<&str>,
) -> Result<bool, String> {
    let id = job["execution_id"].as_str().ok_or("missing execution_id")?;
    let Some(execution) = store.execution(id)?.filter(|v| v["status"] == "unknown") else {
        return Ok(false);
    };
    let Some(owner) = job["fire_claim"]["by"].as_str().filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let job_id = job["id"].as_str().ok_or("missing job id")?;
    let Some(_guard) = store.claim_fence(job_id, owner)? else {
        return Ok(true);
    };
    let reason = error
        .filter(|s| !s.is_empty())
        .or_else(|| execution["error"].as_str())
        .unwrap_or_default();
    let delivery = {
        let _scope = store.secret_scope();
        store.deliver_failure(job, reason)
    };
    let mut opts = json!({"expected_fire_owner":owner,"delivery_error":delivery.as_ref().ok().and_then(Option::as_deref)});
    if is_retry_run(job) {
        opts["ladder_rung"] = true.into();
    }
    store.mark_failed(job_id, reason, &opts)?;
    delivery.map(|_| true)
}

pub fn external_worker_exited_reason(returncode: Option<i32>) -> String {
    let status = returncode
        .map(|n| n.to_string())
        .unwrap_or_else(|| "None".into());
    format!("Restart-safe cron worker exited with status {status} after adopting this execution, without writing a durable terminal state; whether side effects ran is unknown.")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        fire_claim,
    }
}

crate::native::inputs::required! {
    Execution {
        error,
    }
    Job {
        execution_id,
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claim {
        by || "",
    }
    Execution {
        status,
    }
}

crate::native::inputs::checks! {
    Execution {
        status_is_not_unknown ["status"] ne => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    struct Store {
        owned: bool,
        marked: Cell<bool>,
    }
    impl WorkerFailureStore for Store {
        type Claim<'a> = ();
        type SecretScope<'a> = ();
        fn execution(&self, _: &str) -> Result<Option<Value>, String> {
            Ok(Some(json!({"status":"unknown","error":"exited"})))
        }
        fn claim_fence(&self, _: &str, _: &str) -> Result<Option<()>, String> {
            Ok(self.owned.then_some(()))
        }
        fn secret_scope(&self) {}
        fn deliver_failure(&self, _: &Value, _: &str) -> Result<Option<String>, String> {
            Err("delivery unavailable".into())
        }
        fn mark_failed(&self, _: &str, error: &str, opts: &Value) -> Result<(), String> {
            assert_eq!(error, "exited");
            assert_eq!(opts["expected_fire_owner"], "worker");
            self.marked.set(true);
            Ok(())
        }
    }
    #[test]
    fn lost_claim_stops_delivery_and_delivery_error_still_marks() {
        let job = json!({"id":"a","execution_id":"e","fire_claim":{"by":"worker"}});
        let mut store = Store {
            owned: false,
            marked: Cell::new(false),
        };
        assert_eq!(record_unknown_worker_outcome(&store, &job, None), Ok(true));
        assert!(!store.marked.get());
        store.owned = true;
        assert!(record_unknown_worker_outcome(&store, &job, None).is_err());
        assert!(store.marked.get());
    }
}
