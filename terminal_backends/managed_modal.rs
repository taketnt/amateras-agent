//! Pure execution result handling only. No managed gateway, authentication or provisioning.
use serde_json::{json, Value};

pub const CLIENT_TIMEOUT_GRACE_SECONDS: u64 = 10;
pub fn coerce_number(value: &Value, default: f64) -> f64 {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(default)
}
pub fn request_timeout(value: &Value, default: f64) -> f64 {
    let n = coerce_number(value, default);
    if n > 0.0 {
        n
    } else {
        default
    }
}
pub struct Timeouts {
    pub connect: f64,
    pub poll: f64,
    pub cancel: f64,
}
impl Timeouts {
    pub fn from_settings(settings: &Value) -> Self {
        Self {
            connect: request_timeout(&settings["connect"], 1.0),
            poll: request_timeout(&settings["poll"], 5.0),
            cancel: request_timeout(&settings["cancel"], 5.0),
        }
    }
}
pub fn result_from_body(body: &Value) -> Option<Value> {
    match body["status"].as_str()? {
        "completed" | "failed" | "cancelled" | "timeout" => Some(json!({
            "output":body["output"].as_str().unwrap_or_default(),
            "returncode":body["returncode"].as_i64().unwrap_or(1)
        })),
        _ => None,
    }
}
#[derive(Debug, PartialEq)]
pub enum Poll {
    Pending,
    Finished(Value),
    CancelRequired(i32),
}
pub struct Execution {
    id: String,
    generation: u64,
    deadline: u64,
    finished: bool,
}
impl Execution {
    pub fn new(id: &str, generation: u64, now: u64, timeout: u64) -> Option<Self> {
        if !super::remote_common::valid_id(id) || generation == 0 || timeout == 0 {
            return None;
        }
        Some(Self {
            id: id.into(),
            generation,
            deadline: now
                .checked_add(timeout)?
                .checked_add(CLIENT_TIMEOUT_GRACE_SECONDS)?,
            finished: false,
        })
    }
    pub fn observe(
        &mut self,
        id: &str,
        generation: u64,
        now: u64,
        interrupted: bool,
        response: &Value,
    ) -> Result<Poll, &'static str> {
        if self.finished
            || self.id != id
            || self.generation != generation
            || response
                .get("exec_id")
                .is_some_and(|v| v.as_str() != Some(id))
        {
            return Err("stale remote execution");
        }
        let decision = if interrupted {
            Poll::CancelRequired(130)
        } else if let Some(result) = result_from_body(response) {
            Poll::Finished(result)
        } else if now >= self.deadline {
            Poll::CancelRequired(124)
        } else {
            return Ok(Poll::Pending);
        };
        self.finished = true;
        Ok(decision)
    }
}
