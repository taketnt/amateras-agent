//! Bounded wait with one shared deadline and no automatic tool invocation.
use super::process_registry::{Operation, ProcessHost, ProcessRegistry, RegistryResult};
use crate::tools::process_registry_access::{session_action_allowed, Caller};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub fn max_wait_timeout() -> u64 {
    std::env::var("TERMINAL_TIMEOUT")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(180)
}
pub fn process_deadline_floor(args: &Value) -> Option<f64> {
    if args["action"] != "wait" {
        return None;
    }
    let max = max_wait_timeout() as f64;
    let n = args["timeout"]
        .as_f64()
        .or_else(|| args["timeout"].as_str()?.parse().ok())
        .unwrap_or(max);
    (n.is_finite() && n > 0.0 && max > 0.0).then(|| n.min(max))
}
pub fn oneshot_completion_wait_seconds(config: &Value) -> f64 {
    config["terminal"]["oneshot_completion_wait_seconds"]
        .as_f64()
        .filter(|s| s.is_finite())
        .unwrap_or(600.0)
        .max(0.0)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReturnWhen {
    First,
    All,
}
impl<H: ProcessHost> ProcessRegistry<H> {
    pub fn wait_for_pending_completions(
        &mut self,
        caller: &Caller,
        timeout: Duration,
        poll_interval: Duration,
        when: ReturnWhen,
        mut interrupted: impl FnMut() -> bool,
    ) -> RegistryResult<Value> {
        if !caller.identified() {
            return Err("not_found");
        }
        let mut result = json!({"waited":[],"completed":[],"timed_out":[]});
        if timeout.is_zero() {
            return Ok(result);
        }
        let ids: Vec<_> = self
            .rows
            .iter()
            .filter(|(_, row)| {
                row.notify_on_complete
                    && row.running()
                    && session_action_allowed(&self.host, row, caller)
                    && (caller.task_id.is_empty() || caller.task_id == row.owner.task_id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        if ids.is_empty() {
            return Ok(result);
        }
        for id in &ids {
            self.host
                .authorize(caller, Operation::Wait(&self.rows[id].key, timeout))?;
        }
        result["waited"] = json!(ids);
        let start = Instant::now();
        let mut step = poll_interval.max(Duration::from_millis(50));
        if when == ReturnWhen::First && ids.len() > 1 {
            step = step.min(Duration::from_millis(100))
        }
        'waiting: loop {
            if interrupted() || start.elapsed() >= timeout {
                break;
            }
            let mut done = 0;
            for id in &ids {
                if self.rows[id].running() && self.refresh(id, Duration::ZERO)? {
                    break 'waiting;
                }
                if !self.rows[id].running() {
                    done += 1;
                }
            }
            if done == ids.len() || (when == ReturnWhen::First && done > 0) {
                break;
            }
            std::thread::sleep(step.min(timeout.saturating_sub(start.elapsed())));
        }
        let (pending, done): (Vec<_>, Vec<_>) =
            ids.into_iter().partition(|id| self.rows[id].running());
        let key = if when == ReturnWhen::First && !done.is_empty() {
            "still_running"
        } else {
            "timed_out"
        };
        result["completed"] = json!(done);
        if !pending.is_empty() {
            result[key] = json!(pending)
        }
        Ok(result)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "TERMINAL_TIMEOUT",
        InputType::Integer,
        Some("180"),
    )]
};

crate::native::inputs::fields! {
    Args {
        action,
        timeout,
    }
}

crate::native::inputs::required! {
    Result {
        completed,
        timed_out,
    }
}

crate::native::inputs::assign! {
    Result {
        set_completed ["completed"],
        set_still_running ["still_running"],
        set_timed_out ["timed_out"],
        set_waited ["waited"],
    }
}

crate::native::inputs::checks! {
    Args {
        action_is_not_wait ["action"] ne => "wait",
    }
}
