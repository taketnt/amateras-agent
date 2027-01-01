//! Wire fields for the text input and status subset of /v1/runs.
//! The HTTP adapter owns authorization, durable admission and execution.
use crate::gateway::approval_actor::{Actor, Authority};
use serde_json::{json, Value};

pub fn run_user_message(input: &Value) -> Result<&str, &'static str> {
    let message = match input {
        Value::String(s) => Some(s.as_str()),
        Value::Array(items) => items
            .last()
            .and_then(|v| wire_inputs::Msg(v).content().as_str()),
        _ => None,
    };
    message
        .filter(|s| !s.is_empty())
        .ok_or("expected nonempty text input")
}

/// Return the JSON body and the optional Idempotency-Replayed header for HTTP 202.
pub fn accepted_response(
    run_id: &str,
    status: &str,
    replayed: bool,
) -> (Value, Option<(&'static str, &'static str)>) {
    (
        json!({"run_id":run_id,"status":status,"replayed":replayed}),
        replayed.then_some(("Idempotency-Replayed", "true")),
    )
}

pub fn terminal_run_status(result: &Value) -> Value {
    use crate::native::json_truthy;
    let input = result_inputs::Result(result);
    let interrupted = json_truthy(input.interrupted());
    let partial = json_truthy(input.partial());
    let completed =
        !interrupted && !json_truthy(input.failed()) && !partial && input.completed() != false;
    let status = if interrupted {
        "cancelled"
    } else if completed {
        "completed"
    } else {
        "failed"
    };
    let mut fields =
        json!({"status":status,"completed":completed,"partial":partial,"interrupted":interrupted});
    if completed {
        fields["output"] = json!(input.final_response().as_str().unwrap_or(""));
    } else if let Some(reason) = input.turn_exit_reason().as_str().filter(|v| !v.is_empty()) {
        fields["turn_exit_reason"] = json!(reason);
    }
    if json_truthy(input.pending_steer()) {
        fields["pending_steer"] = input.pending_steer().clone();
    }
    fields
}

use crate::{
    approval::{
        gate::{Choice, Gate},
        gateway_wait::Pending,
        tool_policy::Policy,
    },
    native::stdio::Stdio,
    Agent,
};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(super) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

const BACKLOG_LIMIT: usize = 1000;
// Bound retained text even when an upstream chunk contains a whole answer.
const DELTA_BYTES: usize = 16 * 1024;

#[derive(Clone, Default)]
struct EventLog(std::collections::VecDeque<Value>);

impl EventLog {
    fn push(&mut self, event: Value) {
        if self.0.len() == BACKLOG_LIMIT {
            self.0.pop_front();
        }
        self.0.push_back(event);
    }
    fn after(&self, cursor: i64) -> Option<&Value> {
        let index = self
            .0
            .partition_point(|e| e["seq"].as_i64().unwrap_or(0) <= cursor);
        self.0.get(index)
    }
}

impl Live {
    fn publish(&mut self, mut event: Value) {
        let seq = self.data["seq"].as_u64().unwrap_or(0);
        let timestamp = now();
        event["seq"] = seq.into();
        event["timestamp"] = timestamp.into();
        event["run_id"] = self.data["run_id"].clone();
        Arc::make_mut(&mut self.events).push(event);
        self.data["seq"] = (seq + 1).into();
        self.data["updated_at"] = timestamp.into();
    }
    fn terminal(&self) -> bool {
        !matches!(
            self.data["status"].as_str(),
            Some("queued" | "running" | "stopping" | "waiting_for_approval")
        )
    }
    fn terminal_event(&self) -> Value {
        let state = &self.data;
        let status = state["status"].as_str().unwrap_or("failed");
        let seq = state["seq"].as_i64().unwrap_or(0);
        let mut event = json!({"seq":seq,"event":format!("run.{status}"),"timestamp":state["updated_at"],"run_id":state["run_id"]});
        for key in [
            "output",
            "completed",
            "partial",
            "interrupted",
            "error",
            "turn_exit_reason",
            "reason",
            "steer_evidence",
            "pending_steer",
            "usage",
        ] {
            if let Some(v) = state.get(key) {
                event[key] = v.clone();
            }
        }
        event
    }
    fn available(&self, cursor: i64) -> Option<Value> {
        if let Some(value) = self.events.after(cursor) {
            return Some(value.clone());
        }
        if self.terminal() && self.data["seq"].as_i64().unwrap_or(0) > cursor {
            return Some(self.terminal_event());
        }
        None
    }
}

pub(super) enum ChatUpdate {
    Tool(Value),
    Settled(Value),
    KeepAlive,
}

pub(super) enum StreamItem {
    Event(Value),
    KeepAlive,
    Closed,
}

impl crate::run_agent::LocalToolObserver for Run {
    fn started(&self, id: &str, name: &str) {
        self.tool_event(id, name, json!({"event":"tool.started"}));
    }
    fn completed(&self, id: &str, name: &str, duration: Duration, failed: bool) {
        let seconds = (duration.as_secs_f64() * 1000.).round() / 1000.;
        self.tool_event(
            id,
            name,
            json!({"event":"tool.completed","duration":seconds,"error":failed}),
        );
    }
}

impl Run {
    fn tool_event(&self, id: &str, name: &str, mut frame: Value) {
        let mut live = self.state.lock().unwrap();
        if live.data["status"] != "running" {
            return;
        }
        if frame["event"] == "tool.started" {
            live.tools_started = live.tools_started.saturating_add(1);
        }
        // Correlate normal provider IDs without retaining unbounded or multiline data.
        if !id.is_empty() && id.len() <= 255 && id.bytes().all(|b| b.is_ascii_graphic()) {
            frame["tool_call_id"] = id.into();
        }
        frame["tool"] = name.into();
        frame["preview"] = "".into();
        if let Some(stream) = live.responses.as_mut() {
            stream.observe_local(&frame);
        }
        live.publish(frame);
        self.changed.notify_all();
    }

    pub(super) fn stream_item(&self, cursor: i64, timeout: Duration) -> StreamItem {
        let (live, _) = self
            .changed
            .wait_timeout_while(self.state.lock().unwrap(), timeout, |l| {
                !l.terminal() && l.events.after(cursor).is_none()
            })
            .unwrap();
        if let Some(event) = live.available(cursor) {
            StreamItem::Event(event)
        } else if live.terminal() {
            StreamItem::Closed
        } else {
            StreamItem::KeepAlive
        }
    }
}

/// Settling a shared turn never replays the submitted text as a new request.
/// Only a model response following dispatch proves it was consumed.
fn steering_outcome(mut state: Value, evidence: &str, parent: &Value) -> Value {
    let consumed = evidence == "consumed";
    let completed = consumed && parent["status"] == "completed";
    let status = if completed {
        "completed"
    } else if parent["status"] == "interrupted" {
        // Losing the provider is not a cancellation. A pipe closing before
        // shutdown must have the same outcome as recovery of a live ticket.
        "interrupted"
    } else if parent["status"] == "failed" {
        "failed"
    } else {
        "cancelled"
    };
    state["status"] = status.into();
    state["completed"] = completed.into();
    state["interrupted"] = matches!(status, "cancelled" | "interrupted").into();
    state["last_event"] = format!("run.{status}").into();
    state["steer_evidence"] = evidence.into();
    state["updated_at"] = now().into();
    state
}

struct Live {
    tools_started: u64,
    attached: Vec<(String, Arc<Run>)>,
    data: Value,
    pending: Option<Pending>,
    steer_bytes: usize,
    events: Arc<EventLog>,
    responses: Option<super::api_server_openai_routes::ResponsesStream>,
}

pub(super) struct Run {
    state: Mutex<Live>,
    changed: Condvar,
    interrupts: Arc<crate::agent::interrupt_control::InterruptControl>,
    session: Option<String>,
    author: Option<Value>,
    options: Value,
}

const WAIT: Duration = Duration::from_secs(120);

impl Run {
    fn new(data: Value) -> Self {
        Self {
            state: Mutex::new(Live {
                tools_started: 0,
                data,
                pending: None,
                steer_bytes: 0,
                attached: vec![],
                events: Arc::default(),
                responses: None,
            }),
            changed: Condvar::new(),
            interrupts: Arc::default(),
            session: None,
            author: None,
            options: Value::Null,
        }
    }
    pub fn snapshot(&self) -> Value {
        self.state.lock().unwrap().data.clone()
    }

    /// Response output numbering is independent of the bounded run log.
    /// Index zero (response.created) was already sent with the HTTP headers.
    pub(super) fn response_update(&self, cursor: &mut usize, timeout: Duration) -> ChatUpdate {
        let next = *cursor + 1;
        let (live, _) = self
            .changed
            .wait_timeout_while(self.state.lock().unwrap(), timeout, |live| {
                live.responses
                    .as_ref()
                    .is_none_or(|s| s.events().len() <= next)
                    && matches!(
                        live.data["status"].as_str(),
                        Some("queued" | "running" | "stopping")
                    )
            })
            .unwrap();
        if let Some(event) = live.responses.as_ref().and_then(|s| s.events().get(next)) {
            *cursor = next;
            ChatUpdate::Tool(event.clone())
        } else if matches!(live.data["status"].as_str(), Some("running" | "stopping")) {
            ChatUpdate::KeepAlive
        } else {
            ChatUpdate::Settled(live.data.clone())
        }
    }

    /// A chat stream only exposes tool boundaries. Text and status changes
    /// remain provisional until the durable result is available.
    pub(super) fn chat_update(&self, cursor: &mut i64, timeout: Duration) -> ChatUpdate {
        let (live, _) = self
            .changed
            .wait_timeout_while(self.state.lock().unwrap(), timeout, |live| {
                while let Some(event) = live.events.after(*cursor) {
                    if matches!(
                        event["event"].as_str(),
                        Some("tool.started" | "tool.completed")
                    ) {
                        return false;
                    }
                    *cursor = event["seq"].as_i64().expect("numbered run event");
                }
                matches!(live.data["status"].as_str(), Some("running" | "stopping"))
            })
            .unwrap();
        if let Some(frame) = live.events.after(*cursor) {
            *cursor = frame["seq"].as_i64().expect("numbered run event");
            return ChatUpdate::Tool(frame.clone());
        }
        if matches!(live.data["status"].as_str(), Some("running" | "stopping")) {
            ChatUpdate::KeepAlive
        } else {
            ChatUpdate::Settled(live.data.clone())
        }
    }
    pub fn wait_for_result(&self) -> Value {
        self.wait_for_change(Duration::from_secs(30))
    }
    pub(super) fn wait_for_change(&self, timeout: Duration) -> Value {
        let (live, _) = self
            .changed
            .wait_timeout_while(self.state.lock().unwrap(), timeout, |l| {
                matches!(l.data["status"].as_str(), Some("running" | "stopping"))
            })
            .unwrap();
        live.data.clone()
    }

    /// Forward only the provider's filtered, provisional text. Status lines,
    /// diagnostics and partially assembled tool calls are not public answers.
    fn publish_progress(&self, event: crate::native::stdio::StreamEvent) {
        let crate::native::stdio::StreamEvent::Text(text) = event else {
            return;
        };
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let mut end = rest.len().min(DELTA_BYTES);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            let (delta, tail) = rest.split_at(end);
            let mut live = self.state.lock().unwrap();
            if live.data["status"] != "running" {
                return;
            }
            live.publish(json!({"event":"message.delta","delta":delta}));
            self.changed.notify_all();
            rest = tail;
        }
    }
    pub fn next_event(&self, cursor: i64) -> Option<Value> {
        let (live, _) = self
            .changed
            .wait_timeout_while(self.state.lock().unwrap(), Duration::from_secs(10), |l| {
                (l.data["status"] == "running"
                    && l.events
                        .0
                        .back()
                        .filter(|e| e["event"] == "run.steered" || e["event"] == "message.delta")
                        .and_then(|v| v["seq"].as_i64())
                        .is_none_or(|s| s <= cursor)
                    && l.data["seq"].as_i64().unwrap_or(0) > cursor)
                    || (l.data["status"] == "stopping"
                        && l.data["seq"].as_i64().unwrap_or(0) <= cursor)
            })
            .unwrap();
        let state = &live.data;
        let seq = state["seq"].as_i64().unwrap_or(0);
        if cursor >= seq {
            return None;
        }
        match state["status"].as_str()? {
            "queued" => live.events.after(cursor).cloned(),
            "running" => live
                .events
                .0
                .back()
                .filter(|e| e["event"] == "run.steered" || e["event"] == "message.delta")
                .filter(|v| v["seq"].as_i64().is_some_and(|s| s > cursor))
                .cloned(),
            "waiting_for_approval" => Some(state["approval"].clone()),
            _ => Some(live.terminal_event()),
        }
    }

    pub fn steer(&self, body: &Value) -> Result<Value, Failure> {
        use crate::agent::interrupt_control::SteerPart;
        let mut live = self.state.lock().unwrap();
        if live.data["status"] != "running" || live.data["delivery"] == "steered" {
            return Err((409, "run_not_accepting_steer"));
        }
        let raw = ["input", "message", "text"]
            .iter()
            .map(|k| &body[*k])
            .find(|v| crate::native::json_truthy(v))
            .unwrap_or(&Value::Null);
        let content = super::api_server::normalize_chat_content(raw, 0);
        let text = content.trim();
        if text.is_empty() {
            return Err((400, "invalid_steer_input"));
        }
        // Bound accepted text across multiple requests, not just each HTTP body.
        if live.steer_bytes.saturating_add(text.len() + 1) > 65536 {
            return Err((413, "input_too_large"));
        }
        if !self.interrupts.steer(SteerPart::new(text)) {
            return Err((409, "steer_not_accepted"));
        }
        live.steer_bytes += text.len() + 1;
        live.publish(json!({"event":"run.steered","accepted":true}));
        self.changed.notify_all();
        Ok(json!({"object":"hermes.run.steer","run_id":live.data["run_id"],"accepted":true}))
    }

    pub fn stop(&self) -> Value {
        self.stop_locked(&mut self.state.lock().unwrap())
    }
    fn stop_locked(&self, live: &mut Live) -> Value {
        match live.data["status"].as_str() {
            Some("waiting_for_approval") => {
                Self::resume(&mut live.data);
                live.pending.take();
            }
            Some("running") => {}
            Some("stopping") => return json!({"run_id":live.data["run_id"],"status":"stopping"}),
            _ => return live.data.clone(),
        }
        self.interrupts.request(None, true, None, None);
        live.data["status"] = "stopping".into();
        live.data["last_event"] = "run.stopping".into();
        let event = live.terminal_event();
        Arc::make_mut(&mut live.events).push(event);
        live.data["updated_at"] = now().into();
        self.changed.notify_all();
        json!({"run_id":live.data["run_id"],"status":"stopping"})
    }

    fn ask(
        &self,
        authority: Authority,
        request_id: String,
        tool: &str,
        args: &Value,
        permanent: bool,
    ) -> Choice {
        let (pending, rx) = Pending::start(WAIT, authority);
        {
            let mut live = self.state.lock().unwrap();
            if live.data["status"] != "running" {
                return Choice::Deny;
            }
            let state = &mut live.data;
            let seq = state["seq"].as_u64().unwrap_or(0);
            let id = state["run_id"].as_str().unwrap().to_owned();
            let choices = if permanent {
                json!(["once", "session", "always", "deny"])
            } else {
                json!(["once", "session", "deny"])
            };
            let operation = if args["todos"].is_null() {
                "read"
            } else if args["merge"] == true {
                "merge"
            } else {
                "replace"
            };
            let count = args["todos"].as_array().map_or(0, Vec::len);
            let timestamp = now();
            state["approval"] = json!({"event":"approval.request","run_id":id,"request_id":request_id,
                "seq":seq,"timestamp":timestamp,"choices":choices,"tool":tool,"timeout_s":WAIT.as_secs(),
                "description":format!("{tool}: {operation} ({count})")});
            state["status"] = "waiting_for_approval".into();
            state["updated_at"] = timestamp.into();
            let event = state["approval"].clone();
            Arc::make_mut(&mut live.events).push(event);
            live.pending = Some(pending);
            self.changed.notify_all();
        }
        let result = rx.recv_timeout(WAIT);
        let mut live = self.state.lock().unwrap();
        // Serialize timeout with resolution, including a send just before we reacquired the lock.
        let answer = result.or_else(|_| rx.try_recv()).unwrap_or(Choice::Deny);
        live.pending = None;
        // A successful HTTP response already withdrew the request before releasing the lock.
        if live.data["status"] == "waiting_for_approval" {
            Self::resume(&mut live.data);
        }
        if live.data["status"] == "running" {
            answer
        } else {
            Choice::Deny
        }
    }

    fn resume(state: &mut Value) {
        state["seq"] = (state["approval"]["seq"].as_u64().unwrap() + 1).into();
        state.as_object_mut().unwrap().remove("approval");
        state["status"] = "running".into();
        state["updated_at"] = now().into();
    }

    pub fn respond(&self, body: &Value, actor: &Actor) -> Result<Value, Failure> {
        let id = body["request_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 256)
            .ok_or((400, "invalid_approval_request"))?;
        if body.as_object().map(|m| m.len()) != Some(2) {
            return Err((400, "invalid_approval_request"));
        }
        let choice = match body["choice"].as_str() {
            Some("once") => Choice::Once,
            Some("session") => Choice::Session,
            Some("always") => Choice::Always,
            Some("deny") => Choice::Deny,
            _ => return Err((400, "invalid_approval_choice")),
        };
        let mut live = self.state.lock().unwrap();
        let request = &live.data["approval"];
        let stale = (409, "approval_not_pending");
        if request["request_id"] != id {
            return Err(stale);
        }
        if !request["choices"]
            .as_array()
            .unwrap()
            .contains(&body["choice"])
        {
            return Err((400, "invalid_approval_choice"));
        }
        if !live
            .pending
            .as_mut()
            .ok_or(stale)?
            .resolve(actor, choice)
            .map_err(|reason| (403, reason))?
        {
            return Err(stale);
        }
        live.pending = None;
        Self::resume(&mut live.data);
        Ok(
            json!({"object":"hermes.run.approval_response","run_id":live.data["run_id"],"request_id":id,"choice":body["choice"],"resolved":1}),
        )
    }

    fn execute(
        self: Arc<Self>,
        input: Value,
        options: Value,
        history: Vec<Value>,
        save: Option<super::api_server_openai_routes::CompletionRequest>,
        store: Arc<Store>,
        gate: Gate,
    ) {
        let started = std::time::Instant::now();
        let mut agent = Agent {
            tool_observer: Some(self.clone()),
            approvals: gate,
            interrupts: self.interrupts.clone(),
            history,
            ..Agent::default()
        };
        let mut provider =
            Stdio::with_request_options(options, |event| self.publish_progress(event));
        let result = crate::agent::conversation_loop::run_content(
            &mut agent,
            &input,
            &mut provider,
            12,
            None,
            None,
        );
        let mut fields = match result {
            Ok(answer) => terminal_run_status(&json!({"final_response":answer})),
            Err(_) if Stdio::peer_closed() => {
                json!({"status":"interrupted","completed":false,"interrupted":true,
                "partial":false,"last_event":"run.interrupted","error":"The provider connection closed before the run settled."})
            }
            Err(e) if e == "turn interrupted" => terminal_run_status(&json!({"interrupted":true})),
            Err(e) => {
                let mut failure = terminal_run_status(
                    &json!({"failed":true,"partial":e=="step budget exhausted"}),
                );
                failure["error"] = json!("Agent turn failed");
                failure
            }
        };
        let usage = agent.usage.snapshot();
        let mut live = self.state.lock().unwrap();
        if live.data["status"] == "stopping" {
            fields = terminal_run_status(&json!({"interrupted":true}));
            fields["seq"] = (live.data["seq"].as_u64().unwrap_or(0) + 1).into();
            fields["last_event"] = "run.cancelled".into();
        }
        let tickets = self.interrupts.reconcile_steer_tickets();
        let outcomes: Vec<_> = live
            .attached
            .iter()
            .map(|(id, run)| {
                let evidence = tickets.get(id).copied().unwrap_or("unknown");
                let evidence = if evidence == "pending" {
                    self.interrupts.withdraw_steer(id);
                    "unknown"
                } else {
                    evidence
                };
                steering_outcome(run.snapshot(), evidence, &fields)
            })
            .collect();
        if let Some(text) = self.interrupts.drain_pending(false) {
            fields["pending_steer"] = text.into();
        }
        fields["usage"] = json!({"input_tokens":usage["input_tokens"],"output_tokens":usage["output_tokens"],"total_tokens":usage["total_tokens"]});
        if live.data["session_id"].is_string() {
            fields["usage"]["api_call_count"] = usage["api_call_count"].clone();
            fields["usage"]["tool_call_count"] = live.tools_started.into();
            for key in [
                "cache_read_tokens",
                "cache_write_tokens",
                "reasoning_tokens",
            ] {
                fields["usage"][key] = usage[key].clone();
            }
        }
        fields["updated_at"] = json!(now());
        if let Some(stream) = live
            .responses
            .as_ref()
            .filter(|_| fields["status"] == "completed")
        {
            let items = stream.committed_tools();
            if !items.is_empty() {
                fields["response_items"] = items.into();
            }
        }
        let state = &mut live.data;
        state
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let saved = save.and_then(|mut request| {
            let envelope = request.snapshot(state).ok()?;
            request.history.retain(|row| row["role"] != "system");
            request
                .history
                .push(json!({"role":"user","content":request.input}));
            request
                .history
                .push(json!({"role":"assistant","content":state["output"]}));
            Some(super::api_server_run_idempotency::StoredTurn {
                envelope,
                history: request.history,
                conversation: request.conversation,
            })
        });
        let failed = store
            .finish_group(state, saved, &outcomes, &input, self.author.as_ref())
            .is_err();
        if failed {
            state["status"] = "interrupted".into();
            state["error"] = "Result storage failed".into();
            state["completed"] = false.into();
            state.as_object_mut().unwrap().remove("output");
            state.as_object_mut().unwrap().remove("response_items");
            if state["session_id"].is_string() {
                // The pair rolled back. Release a reservation if the status
                // store is still writable, preserving the interruption for retries.
                state["last_event"] = "run.interrupted".into();
                state["interrupted"] = true.into();
                let _ = store.update_status(state, None);
            }
        }
        // Publish the sample before waking a waiter that might immediately probe health.
        store
            .metrics
            .lock()
            .unwrap()
            .record(now(), &usage, started.elapsed());
        for ((_, follower), mut outcome) in live.attached.iter().zip(outcomes) {
            if failed {
                outcome["status"] = "interrupted".into();
                outcome["last_event"] = "run.interrupted".into();
                outcome["completed"] = false.into();
                outcome["interrupted"] = true.into();
                outcome["error"] = "Result storage failed".into();
            }
            follower.state.lock().unwrap().data = outcome;
            follower.changed.notify_all();
        }
        self.changed.notify_all();
    }
}

use super::api_server_run_idempotency::Store;
use sha2::{Digest, Sha256};

/// One worker owns the shared stdio stream. A queued turn retains its own
/// approvals, request options and history until claimed or withdrawn.
struct Work {
    run: Arc<Run>,
    input: Value,
    options: Value,
    history: Vec<Value>,
    refresh_session: Option<String>,
    save: Option<super::api_server_openai_routes::CompletionRequest>,
    gate: Gate,
}

const MAX_WAITING: usize = 8;

// Transport history is short-lived and independent of durable terminal status.
// Keep only event frames, never the worker, approval channel or request history.
// A live subscriber owns its Arc even after a record ages out of this cache.
const STREAM_TTL: f64 = 300.;
const MAX_RECENT: usize = 32;
struct Recent {
    id: String,
    created: f64,
    frames: Arc<EventLog>,
}
#[derive(Default)]
struct Archive(std::collections::VecDeque<Recent>);
impl Archive {
    fn sweep(&mut self, at: f64) {
        self.0.retain(|item| at - item.created <= STREAM_TTL);
    }
    fn remember(&mut self, live: &Live, at: f64) {
        if !live.terminal() || live.events.0.is_empty() {
            return;
        }
        let Some(created) = live.data["created_at"].as_f64() else {
            return;
        };
        let Some(id) = live.data["run_id"].as_str() else {
            return;
        };
        if at - created > STREAM_TTL {
            return;
        }
        self.sweep(at);
        self.0.push_back(Recent {
            id: id.to_owned(),
            created,
            frames: live.events.clone(),
        });
        while self.0.len() > MAX_RECENT
            || self.0.iter().map(|item| item.frames.0.len()).sum::<usize>() > BACKLOG_LIMIT
        {
            self.0.pop_front();
        }
    }
    fn frames(&mut self, id: &str, at: f64) -> Option<Arc<EventLog>> {
        self.sweep(at);
        self.0
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.frames.clone())
    }
}

#[derive(Default)]
struct Dispatcher {
    recent: Archive,
    current: Option<Arc<Run>>,
    waiting: std::collections::VecDeque<Work>,
}
impl Dispatcher {
    fn replace_head(&mut self, run: Arc<Run>) {
        let at = now();
        self.recent.sweep(at);
        if let Some(old) = self.current.replace(run) {
            let live = old.state.lock().unwrap();
            self.recent.remember(&live, at);
            for (_, child) in &live.attached {
                self.recent.remember(&child.state.lock().unwrap(), at);
            }
        }
    }
    fn sweep_head(&mut self) {
        if self.waiting.is_empty()
            && !Stdio::input_pending()
            && self.current.as_ref().is_some_and(|r| {
                let live = r.state.lock().unwrap();
                live.terminal()
                    && live.data["created_at"]
                        .as_f64()
                        .is_some_and(|t| now() - t > STREAM_TTL)
            })
        {
            self.current = None;
        }
    }
    fn busy(&self) -> bool {
        Stdio::input_pending()
            || !self.waiting.is_empty()
            || self
                .current
                .as_ref()
                .is_some_and(|r| !r.state.lock().unwrap().terminal())
    }
    fn find(&self, id: &str) -> Option<Arc<Run>> {
        if let Some(head) = &self.current {
            if let Some((_, run)) = head
                .state
                .lock()
                .unwrap()
                .attached
                .iter()
                .find(|(key, _)| key == id)
            {
                return Some(run.clone());
            }
        }
        self.current
            .iter()
            .chain(self.waiting.iter().map(|w| &w.run))
            .find(|r| r.state.lock().unwrap().data["run_id"] == id)
            .cloned()
    }
    fn drain(queue: Arc<Mutex<Self>>, mut work: Work, store: Arc<Store>) {
        loop {
            let finished = work.run.clone();
            // A preceding queued turn may have committed a new pair since
            // admission. Read only after the head has fully settled.
            let refreshed = work
                .refresh_session
                .take()
                .map(|id| store.chat_history(&id, &work.history))
                .transpose();
            if let Ok(history) = refreshed {
                if let Some(history) = history {
                    work.history = history;
                }
                work.run.execute(
                    work.input,
                    work.options,
                    work.history,
                    work.save,
                    store.clone(),
                    work.gate,
                );
            } else {
                let mut live = finished.state.lock().unwrap();
                let state = &mut live.data;
                state["updated_at"] = now().into();
                state["status"] = "failed".into();
                state["completed"] = false.into();
                state["last_event"] = "run.failed".into();
                state["error"] = "Session history unavailable".into();
                if store.update_status(state, None).is_err() {
                    state["status"] = "interrupted".into();
                    state["last_event"] = "run.interrupted".into();
                }
                finished.changed.notify_all();
            }
            // The provider reader may outlive the cancelled agent. The next
            // job remains withdrawable until that reply is fully discarded.
            Stdio::wait_for_input_release();
            let mut q = queue.lock().unwrap();
            // A new admission may have replaced a terminal head before we
            // reacquired the lock. Only its own worker can drain that queue.
            if !q
                .current
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &finished))
            {
                return;
            }
            if Stdio::peer_closed() {
                // Never promote an unclaimed turn once its provider has gone.
                // Preserve the next sequence after run.queued for live readers
                // and durable replay. A failed commit leaves recovery to startup.
                while let Some(waiter) = q.waiting.pop_front() {
                    let mut live = waiter.run.state.lock().unwrap();
                    let state = &mut live.data;
                    state["status"] = "interrupted".into();
                    state["interrupted"] = true.into();
                    state["completed"] = false.into();
                    state["last_event"] = "run.interrupted".into();
                    state["updated_at"] = now().into();
                    state["error"] = "The provider connection closed before dispatch.".into();
                    if store.update_status(state, None).is_err() {
                        state["error"] = "Result storage failed".into();
                    }
                    q.recent.remember(&live, now());
                    waiter.run.changed.notify_all();
                }
                return;
            }
            let Some(next) = q.waiting.pop_front() else {
                return;
            };
            q.replace_head(next.run.clone());
            {
                let mut live = next.run.state.lock().unwrap();
                if live.data["status"] == "queued" {
                    live.data["status"] = "running".into();
                    live.publish(json!({"event":"run.started"}));
                    next.run.changed.notify_all();
                }
            }
            work = next;
        }
    }
}

// This binding is independent from the gateway channel key. A client
// addresses a transcript explicitly, never through an untrusted metadata field.
#[derive(Default)]
pub(super) struct TranscriptBinding {
    id: Option<String>,
    author: Option<Value>,
}
impl TranscriptBinding {
    pub(super) fn parse(
        body: &mut Value,
        header: Option<&str>,
        chat: bool,
    ) -> Result<Self, Failure> {
        let invalid = (400, "invalid_session_id");
        let fields = body.as_object_mut().ok_or((400, "invalid_request"))?;
        let declared = fields.remove("session_id");
        let explicit = declared
            .as_ref()
            .map(|v| v.as_str().ok_or(invalid))
            .transpose()?;
        let decoded = header
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(super::api_server_store::chat_id)
            .transpose()?;
        let header = decoded.as_deref();
        if explicit.zip(header).is_some_and(|(a, b)| a != b) {
            return Err((400, "session_id_conflict"));
        }
        let id = explicit.or(header);
        if let Some(s) = id {
            super::api_server_store::check_id(s)?;
            if fields.contains_key("previous_response_id")
                || fields.contains_key("conversation")
                || fields.contains_key("conversation_history")
            {
                return Err((400, "conflicting_session_history"));
            }
            if chat && fields.get("store").is_some_and(|v| v == false) {
                return Err((400, "conflicting_storage_policy"));
            }
        }
        let author = match fields.remove("author") {
            None | Some(Value::Null) => None,
            Some(v) if v.is_object() => crate::agent::turn_author::parse_turn_author(&v),
            _ => return Err((400, "invalid_author")),
        };
        Ok(Self {
            id: id.map(str::to_owned),
            author,
        })
    }
    fn apply(&self, body: &mut Value, surface: &str) {
        if let Some(id) = &self.id {
            body["api_session_id"] = id.as_str().into();
            body["surface"] = surface.into();
        }
        if let Some(author) = &self.author {
            body["turn"]["author"] = author.clone();
        }
    }
    pub(super) fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
}

pub(super) struct Runs {
    audio: bool,
    max_concurrent: usize,
    bound: std::net::SocketAddr,
    queue: Arc<Mutex<Dispatcher>>,
    policy: Policy,
    remember: bool,
    pub(super) store: Arc<Store>,
}
pub(super) type Failure = (u16, &'static str);
const STORAGE: Failure = (503, "run_store_unavailable");
impl Runs {
    pub(super) fn health(&self) -> (bool, bool, Value) {
        let (busy, queued) = {
            let queue = self.queue.lock().unwrap();
            (queue.busy(), queue.waiting.len())
        };
        let count = self.store.receipt_count();
        let mut status = self.store.metrics.lock().unwrap().snapshot(now());
        status["state"] = "connected".into();
        status["host"] = self.bound.ip().to_string().into();
        status["port"] = self.bound.port().into();
        status["stored_runs"] = count.into();
        status["active_runs"] = usize::from(busy).into();
        status["queued_runs"] = queued.into();
        (busy, count.is_some(), status)
    }
    pub fn open(
        token: &str,
        bound: std::net::SocketAddr,
        max_concurrent: usize,
        audio: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            bound,
            audio,
            max_concurrent,
            queue: Default::default(),
            policy: Policy::gateway_policy()?,
            remember: match std::env::var("AMATERAS_REMEMBER_APPROVALS") {
                Err(std::env::VarError::NotPresent) => false,
                Ok(v) if v == "1" => true,
                Ok(v) if v == "0" => false,
                _ => return Err("invalid AMATERAS_REMEMBER_APPROVALS".into()),
            },
            store: Arc::new(Store::open(token)?),
        })
    }
    pub fn find(&self, id: &str) -> Result<Arc<Run>, Failure> {
        let mut q = self.queue.lock().unwrap();
        q.sweep_head();
        if let Some(run) = q.find(id) {
            // A deleted session also removes access to cached run receipts.
            if run.state.lock().unwrap().data["session_id"].is_string()
                && self
                    .store
                    .status_for_run(id)
                    .map_err(|_| STORAGE)?
                    .is_none()
            {
                return Err((404, "run_not_found"));
            }
            if super::api_server_run_idempotency::expired(&run.state.lock().unwrap().data, now()) {
                return Err((404, "run_not_found"));
            }
            return Ok(run);
        }
        let state = self
            .store
            .status_for_run(id)
            .map_err(|_| STORAGE)?
            .ok_or((404, "run_not_found"))?;
        let run = Run::new(state);
        if let Some(frames) = q.recent.frames(id, now()) {
            run.state.lock().unwrap().events = frames;
        }
        Ok(Arc::new(run))
    }

    pub fn withdraw(&self, id: &str, stop: bool) -> Result<Value, Failure> {
        // Claim and withdrawal use the same lock. Commit first, then
        // discard the payload and notify existing SSE readers.
        let mut q = self.queue.lock().unwrap();
        if let Some(i) = q
            .waiting
            .iter()
            .position(|w| w.run.state.lock().unwrap().data["run_id"] == id)
        {
            let run = q.waiting[i].run.clone();
            let mut live = run.state.lock().unwrap();
            let mut state = live.data.clone();
            state["status"] = "cancelled".into();
            state["reason"] = "withdrawn".into();
            state["interrupted"] = true.into();
            state["completed"] = false.into();
            state["last_event"] = "run.cancelled".into();
            state["updated_at"] = now().into();
            self.store
                .update_status(&state, None)
                .map_err(|_| STORAGE)?;
            live.data = state.clone();
            q.recent.remember(&live, now());
            q.waiting.remove(i);
            run.changed.notify_all();
            return Ok(state);
        }
        drop(q);
        let run = self.find(id)?;
        if stop && run.snapshot()["delivery"] != "steered" {
            Ok(run.stop())
        } else {
            Err((409, "run_not_cancellable"))
        }
    }

    pub fn admit(
        &mut self,
        mut body: Value,
        headers: &super::api_server::AdmissionHeaders,
        actor: &Actor,
        binding: &TranscriptBinding,
    ) -> Result<(Value, bool), Failure> {
        let request =
            super::api_server_openai_routes::CompletionRequest::parse_run(&body, self.audio)
                .map_err(|reason| (400, reason))?;
        binding.apply(&mut body, "runs");
        self.admit_turn(body, &request, headers, actor)
    }

    pub fn stored_response(&self, id: &str, delete: bool) -> Result<Value, Failure> {
        let missing = (404, "response_not_found");
        if delete {
            return self
                .store
                .delete_response(id)
                .map_err(|_| STORAGE)?
                .then(|| json!({"id":id,"object":"response","deleted":true}))
                .ok_or(missing);
        }
        // The worker commits under the run lock. Take the locks in the
        // same order so a reader never combines two different revisions.
        let current = self.queue.lock().unwrap().current.clone();
        let live = current.as_ref().map(|r| r.state.lock().unwrap());
        let mut env = self
            .store
            .response(id, false)
            .map_err(|_| STORAGE)?
            .ok_or(missing)?;
        if env["status"] == "in_progress" {
            if let Some(live) =
                live.filter(|l| l.data["run_id"].as_str() == id.strip_prefix("resp_"))
            {
                if live.terminal() {
                    return Err(STORAGE);
                }
                if let Some(stream) = &live.responses {
                    env["output"] = stream.committed_tools().into();
                }
            }
        }
        Ok(env)
    }

    pub fn admit_completion(
        &mut self,
        request: &super::api_server_openai_routes::CompletionRequest,
        headers: &super::api_server::AdmissionHeaders,
        actor: &Actor,
        binding: &TranscriptBinding,
    ) -> Result<(Value, bool), Failure> {
        let mut body = json!({"input":request.input});
        binding.apply(&mut body, if request.chat { "chat" } else { "responses" });
        self.admit_turn(body, request, headers, actor)
    }

    pub(super) fn local_toolsets(&self) -> Value {
        let enabled = self.policy.evaluate("todo_list", &json!({}))
            != crate::approval::tool_policy::Decision::Deny;
        json!({"object":"list","platform":"api_server","data":[
            {"name":"todo","label":"To-do list","description":"Manage tasks within the local turn",
             "tools":["todo_list"],"configured":true,"enabled":enabled}]})
    }

    pub(super) fn admit_session(
        &mut self,
        id: &str,
        turn: Value,
        headers: &super::api_server::AdmissionHeaders,
    ) -> Result<(Arc<Run>, bool), Failure> {
        // Author labels never become model instructions or approval principals.
        let mut input = turn.clone();
        if let Some(fields) = input.as_object_mut() {
            fields.remove("author");
            fields.remove("require_model_lock");
        }
        if input["input"].is_array() {
            input["input"] = json!([{"role":"user","content":input["input"]}]);
        }
        let request =
            super::api_server_openai_routes::CompletionRequest::parse_run(&input, self.audio)
                .map_err(|s| (400, s))?;
        let actor = Actor::local_operator();
        let (receipt, replayed) = self.admit_turn(
            json!({"api_session_id":id,"turn":turn}),
            &request,
            headers,
            &actor,
        )?;
        let run = self.find(receipt["run_id"].as_str().ok_or(STORAGE)?)?;
        Ok((run, replayed))
    }
    fn admit_turn(
        &mut self,
        body: Value,
        request: &super::api_server_openai_routes::CompletionRequest,
        headers: &super::api_server::AdmissionHeaders,
        actor: &Actor,
    ) -> Result<(Value, bool), Failure> {
        let policy = super::api_server_run_busy::parse_if_busy(&body)
            .map_err(|_| (400, "invalid_if_busy"))?;
        let queue_requested = policy.is_some();
        let key = &headers.idempotency;
        let mut identity = json!({"body":body,"gateway_session_key":headers.session});
        if let Some(id) = request.context_id.as_deref() {
            identity["context_id"] = json!(id);
        }
        let fp = format!("{:x}", Sha256::digest(identity.to_string().as_bytes()));
        if let Some(k) = key {
            if k.is_empty() || k.len() > 255 || !k.bytes().all(|b| b.is_ascii_graphic()) {
                return Err((400, "invalid_idempotency_key"));
            }
            if let Some((prior, state)) = self.store.lookup(k).map_err(|_| STORAGE)? {
                if prior != fp {
                    return Err((409, "idempotency_key_conflict"));
                }
                let id = required_inputs::Record(&state)
                    .run_id()
                    .map_err(|_| STORAGE)?
                    .as_str()
                    .ok_or(STORAGE)?;
                let snapshot = self.find(id)?.snapshot();
                let status = snapshot["status"].as_str().ok_or(STORAGE)?;
                let mut accepted = accepted_response(id, status, true).0;
                if queue_requested {
                    accepted["delivery"] = snapshot["delivery"].clone();
                }
                return Ok((accepted, true));
            }
        }
        let mut queue = self.queue.lock().unwrap();
        // Completed idempotent requests are still readable after disconnect.
        if Stdio::peer_closed() {
            return Err((503, "provider_disconnected"));
        }
        let busy = queue.busy();
        // Count admitted work before modifying the head or reserving a key.
        // Disabling the configurable cap keeps the stdio queue bound intact.
        if busy && self.max_concurrent > 0 {
            let active = queue.current.as_ref().map_or(0, |run| {
                let live = run.state.lock().unwrap();
                if live.terminal() {
                    0
                } else {
                    1 + live.attached.len()
                }
            });
            if active + queue.waiting.len() >= self.max_concurrent {
                return Err((429, "rate_limit_exceeded"));
            }
        }
        if busy && !queue_requested {
            return Err((429, "run_busy"));
        }
        if queue.waiting.len() >= MAX_WAITING {
            return Err((429, "run_queue_full"));
        }

        let sid = body["api_session_id"].as_str();
        let mut history = if let Some(id) = sid {
            // For an addressed transcript the durable conversation is
            // authoritative. A per-request system instruction can override it.
            let system = request
                .history
                .first()
                .filter(|m| m["role"] == "system")
                .map(std::slice::from_ref)
                .unwrap_or_default();
            let rows = self.store.chat_history(id, system)?;
            if busy {
                system.to_vec()
            } else {
                rows
            }
        } else {
            request.history.clone()
        };
        // Resolve the head only for a new admission. Replaying a completed
        // request must never move an active conversation backwards.
        let prior = if request.explicit_history {
            None
        } else if let Some(parent) = &request.previous {
            Some(
                self.store
                    .response(parent, true)
                    .map_err(|_| STORAGE)?
                    .ok_or((404, "previous_response_not_found"))?,
            )
        } else if let Some(name) = &request.conversation {
            self.store.conversation_history(name).map_err(|_| STORAGE)?
        } else {
            None
        };
        if let Some(prior) = prior {
            let system = history
                .first()
                .is_some_and(|m| m["role"] == "system")
                .then(|| history.remove(0));
            history.splice(0..0, prior.as_array().ok_or(STORAGE)?.iter().cloned());
            if request.truncate {
                super::api_server::auto_truncate_response_history(
                    &mut history,
                    super::api_server::RESPONSES_AUTO_TRUNCATION_HISTORY_LIMIT,
                );
            }
            if let Some(row) = system {
                history.insert(0, row);
            }
        }
        // A restart can change the provider mode while stored turns remain.
        if !self.audio && super::api_server_media_parts::messages_carry_audio(&history) {
            return Err((400, "unsupported_content_type"));
        }
        if history.len() > 4096
            || serde_json::to_vec(&history).map_err(|_| STORAGE)?.len() > 4 * 1024 * 1024
        {
            return Err((413, "history_too_large"));
        }
        let save = request.store.then(|| {
            let mut copy = request.clone();
            copy.history = history.clone();
            copy
        });
        let timestamp = now();
        let id = self.store.new_id().map_err(|_| STORAGE)?;
        // Only an explicit named run in the same session may interrupt
        // the current head. Hold its lock through durable admission so
        // failed requests and retries can never stop unrelated work.
        let session =
            (sid.is_none() && !request.chat && !request.responses && !headers.session.is_empty())
                .then(|| headers.session.clone());
        let target = queue.current.clone().filter(|head| {
            busy && session.is_some()
                && session == head.session
                && (policy == Some("interrupt")
                    || (policy == Some("steer")
                        && head.options == request.options
                        && request.previous.is_none()
                        && history.is_empty()
                        && body["input"].is_string()
                        && body.get("instructions").is_none()))
        });
        let mut locked = target
            .as_ref()
            .map(|head| head.state.lock().unwrap())
            .filter(|live| {
                matches!(
                    live.data["status"].as_str(),
                    Some("running" | "waiting_for_approval")
                )
            });
        let steer_text = request.input.as_str().unwrap_or_default().trim();
        let steer = policy == Some("steer")
            && !steer_text.is_empty()
            && locked.as_ref().is_some_and(|live| {
                live.data["status"] == "running"
                    && live.attached.len() < 64
                    && live.steer_bytes.saturating_add(steer_text.len() + 1) <= 65536
            });
        if steer {
            let mut state = json!({"run_id":id,"object":"hermes.run","status":"running","delivery":"steered","created_at":timestamp,"updated_at":timestamp});
            let follower = Arc::new(Run::new(state.clone()));
            {
                let mut live = follower.state.lock().unwrap();
                live.publish(json!({"event":"run.steered","accepted":true}));
                state = live.data.clone();
            }
            self.store
                .reserve(key.as_deref(), &fp, &state, None, None)
                .map_err(|_| STORAGE)?;
            let head = target.as_ref().expect("locked head");
            let live = locked.as_mut().expect("validated steering target");
            let mut part = crate::agent::interrupt_control::SteerPart::new(steer_text);
            part.ticket = Some(id.clone());
            head.interrupts.steer(part);
            live.steer_bytes += steer_text.len() + 1;
            live.attached.push((id.clone(), follower));
            live.publish(json!({"event":"run.steered","accepted":true}));
            head.changed.notify_all();
            let mut accepted = accepted_response(&id, "started", false).0;
            accepted["delivery"] = "steered".into();
            return Ok((accepted, false));
        }
        if policy != Some("interrupt") {
            locked = None;
        }
        let delivery = if locked.is_some() {
            "interrupted"
        } else if busy {
            "queued"
        } else {
            "started"
        };
        let mut state = json!({"run_id":id,"object":"hermes.run","status":if busy{"queued"}else{"running"},"created_at":timestamp,"updated_at":timestamp});
        if let Some(id) = sid {
            state["session_id"] = id.into();
        }
        if queue_requested {
            state["delivery"] = delivery.into();
        }
        let mut options = request.options.clone();
        let persist = sid.is_some() && body["turn"]["require_model_lock"] == true;
        if let Some(id) = sid {
            if persist {
                state["runtime"] = json!({"provider":"stdio","model":super::api_server_openai_routes::LOCAL_MODEL,"model_lock":"accepted","route_source":"raw_request"});
            } else if let Some(settings) = self.store.session_options(id, &options)? {
                options = settings;
                let runtime = json!({"provider":"stdio","model":super::api_server_openai_routes::LOCAL_MODEL,"model_lock":"accepted","route_source":"session_model_lock"});
                state["runtime"] = runtime;
            }
        }
        let mut local = Run::new(state.clone());
        local.session = session;
        local.author = sid.and_then(|_| body["turn"].get("author").cloned());
        local.options = options.clone();
        let run = Arc::new(local);
        run.state.lock().unwrap().responses = request.local_stream(&state);
        if busy {
            run.state
                .lock()
                .unwrap()
                .publish(json!({"event":"run.queued"}));
            state = run.snapshot();
        }
        let waiter = run.clone();
        let authority = Authority::requester_only(actor);
        let ids = self.store.clone();
        let mut gate = Gate::new(self.policy.clone(), move |name, args, permanent| match ids
            .new_id()
        {
            Ok(id) => waiter.ask(
                authority.clone(),
                id.replacen("run_", "approval_", 1),
                name,
                args,
                permanent,
            ),
            Err(_) => Choice::Deny,
        });
        if self.remember {
            gate = self
                .store
                .attach_approvals(gate)
                .map_err(|_| (503, "approval_store_unavailable"))?;
        }
        self.store
            .reserve(
                key.as_deref(),
                &fp,
                &state,
                request
                    .store
                    .then(|| request.initial_response(&state))
                    .transpose()
                    .map_err(|_| STORAGE)?
                    .as_ref(),
                persist.then_some(&options),
            )
            .map_err(|_| STORAGE)?;

        if let (Some(head), Some(live)) = (&target, locked.as_mut()) {
            head.stop_locked(live);
        }
        drop(locked);
        // Pass the listener's native capability to outbound media preparation
        // only. Keep it out of persisted session options and steer identity.
        if self.audio {
            options["supports_audio"] = true.into();
        }
        let work = Work {
            run: run.clone(),
            input: request.input.clone(),
            refresh_session: sid.filter(|_| busy).map(str::to_owned),
            options,
            history,
            save,
            gate,
        };
        if busy {
            queue.waiting.push_back(work);
        } else {
            queue.replace_head(run.clone());
            let shared = self.queue.clone();
            let store = self.store.clone();
            if std::thread::Builder::new()
                .spawn(move || Dispatcher::drain(shared, work, store))
                .is_err()
            {
                let mut live = run.state.lock().unwrap();
                let state = &mut live.data;
                state["status"] = "failed".into();
                state["error"] = "Worker unavailable".into();
                self.store.update_status(state, None).map_err(|_| STORAGE)?;
                return Err((503, "worker_unavailable"));
            }
        }
        let mut accepted = accepted_response(&id, "started", false).0;
        if queue_requested {
            accepted["delivery"] = delivery.into();
        }
        Ok((accepted, false))
    }
}

pub fn lookup_room_control_permissions(key: &str) -> Option<&'static str> {
    match key {
        "/stop" | "/cancel" | "/resolve-unknown" => Some("stop"),
        "/approval" | "/clarify" => Some("approve"),
        _ => None,
    }
}

pub fn matches_subagent_text_keys(value: &str) -> bool {
    matches!(value, "goal" | "summary" | "output_tail")
}

pub const ORDERED_SUBAGENT_EVENT_KEYS: &[&str] = &[
    "goal",
    "task_count",
    "task_index",
    "subagent_id",
    "child_session_id",
    "delegation_id",
    "parent_id",
    "depth",
    "model",
    "tool_count",
    "status",
    "summary",
    "duration_seconds",
    "input_tokens",
    "output_tokens",
    "reasoning_tokens",
    "api_calls",
    "cost_usd",
    "files_read",
    "files_written",
    "output_tail",
];

crate::native::inputs::fields! {
    Body {
        conversation_history,
        input,
        instructions,
        message,
        model,
        previous_response_id,
        request_id,
        session_id,
        text || "",
    }
    Event {
        event,
    }
    Kwargs {
        result,
    }
    Msg {
        content,
        role,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        error,
        owner_pid || 0,
        owner_started || 0,
        reason,
        reply || "",
    }
    Result {
        completed,
        error || "agent run failed",
        failed,
        final_response => "",
        interrupted,
        partial,
        pending_steer,
        runtime,
        turn_exit_reason,
    }
    Status {
        delivery_id,
        updated_at => 0,
    }
}

pub const TOOL_COMPLETED_PREVIEW_MAX_CHARS: usize = 500;
pub const RUN_STREAM_WRITE_TIMEOUT: f64 = 5.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    AgentOverrides {
        requested_model,
        requested_provider,
    }
}

crate::native::inputs::required! {
    Entry {
        content,
        role,
    }
    Kw {
        tool_call_id,
    }
    Msg {
        content,
        role,
    }
    Record {
        reason,
        run_id,
        status,
    }
    Result {
        pending_steer,
        turn_exit_reason,
    }
    Row {
        generation,
        target_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Current {
        shutdown_requested_at ["shutdown_requested_at"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Body {
        input_or_message_or_text ["input", "message", "text"],
    }
    Claims {
        status_expires_at_or_expires_at ["status_expires_at", "expires_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Body {
        hosted_room_dispatch,
        room_execution_policy ["_room_execution_policy"],
    }
    Claims {
        expires_at || 0,
        status_expires_at,
    }
    Gate {
        refused,
    }
    Kw {
        tool_call_id,
    }
    Stored {
        conversation_history => [],
        instructions,
        session_id,
    }
}

crate::native::inputs::edits! {
    Current {
        pop_approval remove ["approval"] => null,
    }
}

crate::native::inputs::assign! {
    Body {
        set_delivery ["delivery"],
    }
    Event {
        set_preview ["preview"],
    }
    EventFields {
        set_preview ["preview"],
    }
    Fields {
        set_pending_steer ["pending_steer"],
        set_turn_exit_reason ["turn_exit_reason"],
    }
    Payload {
        set_seq ["seq"],
    }
    Truncation {
        set_requested_seq ["requested_seq"],
    }
}

crate::native::inputs::checks! {
    Result {
        completed_is_not_false ["completed"] ne => false,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
        has_pending_steer ["pending_steer"] truthy,
    }
    Status {
        status_is_not_running ["status"] ne => "running",
    }
}
