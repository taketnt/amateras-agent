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
/// Read the host's image generation limit. A model cannot raise it.
pub fn image_parallel_limit(config: &Value) -> usize {
    let n = &config["image_gen"]["max_parallel_requests"];
    n.as_i64()
        .or_else(|| n.as_str()?.trim().parse().ok())
        .or_else(|| n.as_f64().map(|v| v as i64))
        .unwrap_or(4)
        .clamp(1, MAX_TOOL_WORKERS as i64) as usize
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
    /// Session-scoped declarations are trusted host data, never model arguments.
    fn deadline_registry(&self) -> Option<(&crate::tools::registry::ToolRegistry, &str)> {
        None
    }
    fn stopped(&mut self, _reason: StopReason, _started: &[bool]) {}
    fn activity(&mut self, _running: &[usize]) {}
}

use super::{
    tool_dispatch_helpers::{
        classify_resolved, plan_admissions, BatchAdmission, SERIAL_EXTENDED_DEADLINE,
        SERIAL_UNPARSEABLE_ARGS,
    },
    tool_executor_deadline::ToolTimeouts,
};
use crate::session_rules::{tool_call_entries::canonical_name, turns::coalesce_tool_call_id};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Interrupted,
    Deadline,
    Worker,
    Admission,
    Persistence,
}
struct Stop(StopReason, String);
impl Stop {
    fn new(reason: StopReason, message: &str) -> Self {
        Self(reason, message.into())
    }
    fn persistence() -> Self {
        Self::new(StopReason::Persistence, "tool persistence failed")
    }
}

struct Prepared {
    name: String,
    original: Result<Value, Value>,
    inner: Option<Value>,
}
impl Prepared {
    fn parse(call: &Value, host: &impl AdmissionPolicy) -> Self {
        let function = &call["function"];
        let mut name = canonical_name(function["name"].as_str().unwrap_or_default()).to_owned();
        let original = parse_tool_arguments(&function["arguments"]);
        let mut inner = None;
        if name == "tool_call" {
            if let Some((resolved, args)) = original
                .as_ref()
                .ok()
                .and_then(|v| host.bridge(v))
                .filter(|(n, v)| !n.trim().is_empty() && v.is_object())
            {
                name = canonical_name(&resolved).into();
                inner = Some(args)
            }
        }
        Self {
            name,
            original,
            inner,
        }
    }
    fn effective(&self) -> Option<&Value> {
        self.inner.as_ref().or_else(|| self.original.as_ref().ok())
    }
    fn classify(
        &self,
        cwd: &Path,
        host: &impl ExecutionHost,
        limits: ToolTimeouts,
    ) -> BatchAdmission {
        let Some(args) = self.effective() else {
            return BatchAdmission {
                name: self.name.clone(),
                barrier: Some(SERIAL_UNPARSEABLE_ARGS),
                ..Default::default()
            };
        };
        let mut item = classify_resolved(&self.name, args, cwd, host);
        if item.barrier.is_none() {
            let transport = host
                .deadline_registry()
                .and_then(|(r, s)| r.get_entry(&self.name, s))
                .and_then(|e| e.execution_timeout);
            if limits.extended(transport) {
                item.barrier = Some(SERIAL_EXTENDED_DEADLINE)
            }
        }
        item
    }
}
/// Preview the same segmentation used by the configured executor. A bridge
/// resolution is for scheduling only; the host still authorizes the original.
pub fn plan_with_timeouts(
    calls: &[Value],
    cwd: &Path,
    host: &impl ExecutionHost,
    limits: ToolTimeouts,
) -> BatchPlan {
    plan_admissions(
        calls
            .iter()
            .map(|c| Prepared::parse(c, host).classify(cwd, host, limits)),
    )
}
fn invalid_result(call: &Value, error: &Value) -> Slot {
    Slot {
        row: json!({"role":"tool","tool_call_id":coalesce_tool_call_id(call),"content":error.to_string()}),
        display: error.clone(),
        facts: json!({"executed":false,"error_type":"invalid_arguments"}),
        duration: 0.,
        observation: None,
        subdir_hints: String::new(),
        notices: String::new(),
        blocked: true,
        risk: None,
    }
}

struct Coordinator<'a, H> {
    host: &'a mut H,
    calls: &'a [Value],
    parsed: Vec<Prepared>,
    messages: &'a mut Vec<Value>,
    landing: ConcurrentBatchLanding,
    results: Vec<Option<Slot>>,
    admitted: Vec<bool>,
    started: Vec<bool>,
    cancelled: Arc<AtomicBool>,
    limits: ToolTimeouts,
}
impl<H: ExecutionHost> Coordinator<'_, H> {
    fn check(&self, deadline: Option<Instant>) -> Result<(), Stop> {
        if self.host.interrupted() {
            return Err(Stop::new(
                StopReason::Interrupted,
                "tool execution interrupted",
            ));
        }
        if deadline.is_some_and(|t| Instant::now() >= t) {
            return Err(Stop::new(StopReason::Deadline, "tool deadline exceeded"));
        }
        Ok(())
    }
    fn accept(&mut self, i: usize, slot: Slot) -> Result<(), Stop> {
        if slot.row["role"] != "tool"
            || slot.row["tool_call_id"] != coalesce_tool_call_id(&self.calls[i])
            || slot.row.get("content").is_none()
        {
            return Err(Stop::new(
                StopReason::Worker,
                "tool result identity mismatch",
            ));
        }
        self.results[i] = Some(slot);
        Ok(())
    }
    fn publish(&mut self, end: usize) -> Result<(), Stop> {
        self.landing.segment_progress(
            self.host,
            self.messages,
            &self.admitted,
            &mut self.results,
            end,
        );
        if self.landing.failed() {
            Err(Stop::persistence())
        } else {
            Ok(())
        }
    }
    fn deadline(&self, indices: &[usize], parallel: bool) -> Result<Option<Instant>, Stop> {
        let duration = indices
            .iter()
            .filter_map(|&i| {
                let p = &self.parsed[i];
                self.limits.for_call(
                    parallel,
                    &p.name,
                    p.effective()?,
                    self.host.deadline_registry(),
                )
            })
            .max();
        duration
            .map(|d| {
                Instant::now()
                    .checked_add(d)
                    .ok_or_else(|| Stop::new(StopReason::Deadline, "tool deadline out of range"))
            })
            .transpose()
    }
    fn group(&mut self, indices: &[usize], parallel: bool) -> Result<(), Stop> {
        self.check(None)?;
        let end = indices[indices.len() - 1] + 1;
        let limit = if !parallel {
            1
        } else if indices
            .iter()
            .any(|&i| self.parsed[i].name == "image_generate")
        {
            self.host
                .image_limit()
                .unwrap_or(4)
                .clamp(1, MAX_TOOL_WORKERS)
        } else {
            MAX_TOOL_WORKERS
        };
        let deadline = self.deadline(indices, parallel)?;
        let mut next = indices.iter().copied().peekable();
        let mut running = Vec::with_capacity(limit);
        let (tx, rx) = mpsc::channel();
        let mut last_activity = Instant::now();
        while next.peek().is_some() || !running.is_empty() {
            self.check(deadline)?;
            while running.len() < limit {
                let Some(i) = next.next() else { break };
                self.check(deadline)?;
                let admission = match &self.parsed[i].original {
                    Err(error) => {
                        Admission::Refused(Box::new(invalid_result(&self.calls[i], error)))
                    }
                    Ok(args) => self
                        .host
                        .admit(i, &self.calls[i], args, deadline)
                        .map_err(|e| Stop(StopReason::Admission, e))?,
                };
                self.admitted[i] = true;
                match admission {
                    Admission::Refused(mut slot) => {
                        slot.blocked = true;
                        self.accept(i, *slot)?;
                    }
                    Admission::Authorized(work) => {
                        self.check(deadline)?;
                        let sender = tx.clone();
                        let cancelled = self.cancelled.clone();
                        std::thread::Builder::new()
                            .name(format!("tool-{i}"))
                            .spawn(move || {
                                if cancelled.load(Ordering::Acquire)
                                    || deadline.is_some_and(|t| Instant::now() >= t)
                                {
                                    let _ = sender.send((i, None));
                                    return;
                                }
                                let slot =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                                        .ok();
                                let _ = sender.send((i, slot));
                            })
                            .map_err(|e| Stop(StopReason::Worker, e.to_string()))?;
                        // From this point onward a side effect is possible.
                        self.started[i] = true;
                        running.push(i)
                    }
                }
                self.publish(end)?;
            }
            if running.is_empty() {
                continue;
            }
            self.check(deadline)?;
            let poll = Duration::from_millis(50);
            let wait = deadline.map_or(poll, |t| {
                poll.min(t.saturating_duration_since(Instant::now()))
            });
            match rx.recv_timeout(wait) {
                Ok((i, Some(slot))) => {
                    self.check(deadline)?;
                    running.retain(|&k| k != i);
                    self.accept(i, slot)?;
                    self.publish(end)?;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.check(deadline)?;
                    if last_activity.elapsed() >= Duration::from_secs(5) {
                        self.host.activity(&running);
                        last_activity = Instant::now();
                    }
                }
                _ => {
                    self.check(deadline)?;
                    return Err(Stop::new(StopReason::Worker, "tool worker failed"));
                }
            }
        }
        self.check(None)?;
        if self.landing.next_slot() != end {
            return Err(Stop::persistence());
        }
        Ok(())
    }
    fn execute(&mut self, plan: BatchPlan) -> Result<(), Stop> {
        for segment in plan.segments {
            if segment.parallel {
                self.group(&segment.indices, true)?
            } else {
                for i in &segment.indices {
                    self.group(std::slice::from_ref(i), false)?
                }
            }
        }
        Ok(())
    }
    fn run(&mut self, plan: BatchPlan) -> Result<(), String> {
        if let Err(Stop(reason, error)) = self.execute(plan) {
            self.cancelled.store(true, Ordering::Release);
            self.host.stopped(reason, &self.started);
            self.host.cancel_pending();
            if reason == StopReason::Persistence {
                self.landing
                    .abandon(self.host, self.messages, &mut self.results);
            } else if !self
                .landing
                .finish(self.host, self.messages, &mut self.results)
            {
                return Err("tool persistence failed".into());
            }
            return Err(error);
        }
        if !self
            .landing
            .finish(self.host, self.messages, &mut self.results)
        {
            return Err("tool publication failed".into());
        }
        Ok(())
    }
}

pub fn execute_with_timeouts(
    host: &mut impl ExecutionHost,
    calls: &[Value],
    messages: &mut Vec<Value>,
    cwd: &Path,
    turn_token: String,
    limits: ToolTimeouts,
) -> Result<(), String> {
    if calls.is_empty() {
        return Ok(());
    }
    super::turn_tool_validation::validate_tool_calls(calls)?;
    let parsed: Vec<_> = calls
        .iter()
        .map(|call| Prepared::parse(call, host))
        .collect();
    let plan = plan_admissions(parsed.iter().map(|p| p.classify(cwd, host, limits)));
    let n = calls.len();
    Coordinator {
        host,
        calls,
        parsed,
        messages,
        limits,
        landing: ConcurrentBatchLanding::new(n, turn_token),
        results: (0..n).map(|_| None).collect(),
        admitted: vec![false; n],
        started: vec![false; n],
        cancelled: Arc::new(AtomicBool::new(false)),
    }
    .run(plan)
}

pub fn execute_tool_calls_segmented(
    host: &mut impl ExecutionHost,
    calls: &[Value],
    messages: &mut Vec<Value>,
    cwd: &Path,
    turn_token: String,
    timeout: Option<Duration>,
) -> Result<(), String> {
    execute_with_timeouts(
        host,
        calls,
        messages,
        cwd,
        turn_token,
        ToolTimeouts::uniform(timeout),
    )
}

crate::hermes_cli::config::readers! {
    Cfg {
        image_gen,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ToolCallRef {
        name: String,
        args: serde_json::Map<String, serde_json::Value>,
        task_id: String,
        call_id: String,
        trace: Vec<serde_json::Value>,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ParsedCall {
        tool_call: serde_json::Value,
        name: String,
        args: serde_json::Map<String, serde_json::Value>,
        middleware_trace: Vec<serde_json::Value>,
        parse_error: Option<String>,
        scope_block: Option<String>,
    }
}

pub fn matches_sequential_deadline_exempt_tools(value: &str) -> bool {
    matches!(value, "delegate_task" | "manage_connections")
}

crate::native::inputs::fields! {
    Message {
        content,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text,
        type_field ["type"],
    }
    Result {
        content || [],
    }
}

pub const LARGE_TOOL_RESULT_TRIM_CHARS: usize = 1_000_000;
pub const DEFAULT_IMAGE_PARALLEL_REQUESTS: usize = 4;
pub const DEFAULT_CONCURRENT_TOOL_TIMEOUT_S: f64 = 420.0;
pub const START_ORDER_GATE_TIMEOUT_S: f64 = 120.0;
pub const TOOL_ACTIVITY_HEARTBEAT_INTERVAL_S: f64 = 30.0;
pub const SEQUENTIAL_INTERRUPT_POLL_SECONDS: f64 = 1.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    FunctionResult {
        content,
        text_summary,
    }
    ToolMessage {
        tool_output_risk ["_tool_output_risk"],
    }
}

crate::native::inputs::required! {
    BlockBody {
        error,
    }
    DispatchRefusal {
        error,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Bounded {
        text_summary,
    }
    Cfg {
        image_gen,
    }
    FunctionArgs {
        command => "",
        device,
        path => "",
        workdir,
    }
    ImageGen {
        max_parallel_requests,
    }
    Probe {
        error => "",
        hint => "",
        parameters => {},
    }
    RiskMetadata {
        risk,
    }
}

crate::native::inputs::assign! {
    Bounded {
        set_text_summary ["text_summary"],
    }
    ToolMessage {
        set_display_metadata ["display_metadata"],
    }
}

crate::native::inputs::checks! {
    FunctionArgs {
        device_is_user ["device"] eq => "user",
    }
    RiskMetadata {
        risk_is_not_low ["risk"] ne => "low",
    }
}
