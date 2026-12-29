//! Bounded execution with a single coordinator for admission and durable publication.
use super::{
    tool_batch_publication::{ConcurrentBatchLanding, PublicationHost, Slot},
    tool_dispatch_helpers::{plan_tool_batch_segments, AdmissionPolicy, BatchPlan},
};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
pub const MAX_TOOL_WORKERS: usize = 8;
pub const DEFAULT_CONCURRENT_TOOL_TIMEOUT: Duration = Duration::from_secs(420);
pub fn parse_tool_arguments(raw: &Value) -> Result<Value, Value> {
    raw.as_str().and_then(|s|serde_json::from_str::<Value>(s).ok()).filter(Value::is_object).ok_or_else(||json!({"error":"Invalid tool arguments","message":"Tool arguments must be a valid JSON object; tool was not executed.","executed":false}))
}
pub fn max_workers_for_tool_batch(calls: &[Value], image_limit: Option<usize>) -> usize {
    let max = if calls
        .iter()
        .any(|c| c["function"]["name"] == "image_generate")
    {
        image_limit.unwrap_or(4).clamp(1, MAX_TOOL_WORKERS)
    } else {
        MAX_TOOL_WORKERS
    };
    calls.len().min(max)
}
pub fn plan_tool_execution(
    calls: &[Value],
    cwd: &Path,
    policy: &impl AdmissionPolicy,
) -> BatchPlan {
    plan_tool_batch_segments(calls, cwd, policy)
}
pub type Work = Box<dyn FnOnce() -> Slot + Send>;
pub enum Admission {
    Authorized(Work),
    Refused(Box<Slot>),
}
pub trait ExecutionHost: PublicationHost + AdmissionPolicy {
    /// Apply policy, approval, and dispatch recording on the coordinator thread.
    /// A returned job must honor cancellation, including after the coordinator exits.
    fn admit(
        &mut self,
        index: usize,
        call: &Value,
        args: &Value,
        deadline: Option<Instant>,
    ) -> Result<Admission, String>;
    fn interrupted(&self) -> bool;
    fn image_limit(&self) -> Option<usize> {
        None
    }
    fn cancel_pending(&mut self);
}
/// No subsequent segment is admitted after an interruption or a failed write.
/// Workers own their inputs and cannot publish late results into another turn.
pub fn execute_tool_calls_segmented(
    host: &mut impl ExecutionHost,
    calls: &[Value],
    messages: &mut Vec<Value>,
    cwd: &Path,
    turn_token: String,
    timeout: Option<Duration>,
) -> Result<(), String> {
    if calls.is_empty() {
        return Ok(());
    }
    super::turn_tool_validation::validate_tool_calls(calls)?;
    let args = calls
        .iter()
        .map(|c| {
            parse_tool_arguments(&c["function"]["arguments"])
                .map_err(|_| "invalid tool arguments".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let plan = plan_tool_execution(calls, cwd, host);
    let mut landing = ConcurrentBatchLanding::new(calls.len(), turn_token);
    let mut admitted = vec![false; calls.len()];
    let mut results: Vec<Option<Slot>> = (0..calls.len()).map(|_| None).collect();
    let run = (|| -> Result<(), String> {
        for segment in plan.segments {
            let limit = if segment.parallel {
                let first = segment.indices[0];
                max_workers_for_tool_batch(
                    &calls[first..first + segment.indices.len()],
                    host.image_limit(),
                )
            } else {
                1
            };
            let (tx, rx) = mpsc::channel();
            let mut pending = 0;
            let mut next = segment.indices.into_iter().peekable();
            let mut deadline = None;
            while next.peek().is_some() || pending > 0 {
                if (!segment.parallel && pending == 0) || deadline.is_none() {
                    deadline = timeout.and_then(|d| Instant::now().checked_add(d));
                }
                while pending < limit {
                    if host.interrupted() {
                        return Err("tool execution interrupted".into());
                    }
                    if deadline.is_some_and(|t| Instant::now() >= t) {
                        return Err("tool deadline exceeded".into());
                    }
                    let Some(i) = next.next() else { break };
                    let admission = host.admit(i, &calls[i], &args[i], deadline)?;
                    admitted[i] = true;
                    match admission {
                        Admission::Refused(result) => results[i] = Some(*result),
                        Admission::Authorized(work) => {
                            if host.interrupted() || deadline.is_some_and(|t| Instant::now() >= t) {
                                return Err("tool admission cancelled".into());
                            }
                            let send = tx.clone();
                            std::thread::Builder::new()
                                .name(format!("tool-{i}"))
                                .spawn(move || {
                                    let slot = std::panic::catch_unwind(
                                        std::panic::AssertUnwindSafe(work),
                                    )
                                    .ok();
                                    let _ = send.send((i, slot));
                                })
                                .map_err(|e| e.to_string())?;
                            pending += 1;
                        }
                    }
                    landing.on_progress(host, messages, &admitted, &mut results);
                    if landing.failed() {
                        return Err("tool persistence failed".into());
                    }
                }
                if pending > 0 {
                    let poll = Duration::from_millis(50);
                    let wait = deadline.map_or(poll, |d| {
                        poll.min(d.saturating_duration_since(Instant::now()))
                    });
                    match rx.recv_timeout(wait) {
                        Ok((i, Some(slot))) => {
                            pending -= 1;
                            results[i] = Some(slot);
                            landing.on_progress(host, messages, &admitted, &mut results);
                            if landing.failed() {
                                return Err("tool persistence failed".into());
                            }
                        }
                        Ok((_, None)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Err("tool worker failed".into())
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    if host.interrupted() || deadline.is_some_and(|d| Instant::now() >= d) {
                        return Err("tool execution stopped".into());
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = run {
        host.cancel_pending();
        landing.abandon(host, messages, &mut results);
        return Err(e);
    }
    if !landing.finish(host, messages, &mut results) {
        return Err("tool publication failed".into());
    }
    Ok(())
}
