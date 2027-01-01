//! Durable ownership is always scoped to a unique holder. The acquisition row
//! stays fixed even if a resume changes the active transcript's session id.
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

pub const LEASE_TTL_SECONDS: f64 = 300.;
pub const LEASE_WAIT_SECONDS: f64 = 1800.;
pub const STOPPED_BEFORE_START: &str =
    "Stopped before this turn started. Your message was not processed.";
pub const STOPPED_BEFORE_START_EXIT: &str = "stopped_before_start";
pub const DEFERRED_INPUT: &str = "_persist_after_admission_interrupt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseError {
    Busy,
    Store,
    Lost,
    InvalidIdentity,
}
pub enum Acquisition {
    Acquired {
        expires_at: Option<f64>,
        contended: bool,
    },
    Interrupted {
        hard: bool,
        waited: bool,
        message: Option<String>,
    },
    Timeout,
}
#[derive(Clone, Copy)]
pub struct Activity {
    pub generation: u64,
    pub timestamp: f64,
}
/// All writes must compare the holder in the same transaction. Implementations
/// must never reacquire an expired lease through refresh.
pub trait Authority: Send + Sync {
    fn now(&self) -> f64;
    fn acquire(
        &self,
        session: &str,
        holder: &str,
        ttl: f64,
        wait: f64,
    ) -> Result<Acquisition, LeaseError>;
    fn refresh(
        &self,
        session: &str,
        holder: &str,
        ttl: f64,
        patience: f64,
    ) -> Result<bool, LeaseError>;
    fn release(&self, session: &str, holder: &str) -> Result<(), LeaseError>;
    fn retry_release(&self, session: &str, holder: &str, every: f64, until: f64);
    /// Compare holder and optional activity generation/timestamp atomically before interrupting.
    fn interrupt(&self, holder: &str, message: &str, expected: Option<Activity>) -> bool;
    fn clear_matching_interrupt(&self, holder: &str, message: &str);
    fn durable_session(&self, session: &str) -> Result<bool, LeaseError>;
    fn resume_target(&self, session: &str) -> Result<String, LeaseError>;
    fn reload(&self, session: &str, repair: bool) -> Result<Vec<Value>, LeaseError>;
    fn adopt_unanswered(&self, session: &str, expected: &[Value], loaded: &mut Vec<Value>) -> bool;
}
struct State {
    active: bool,
    stopped: bool,
    deadline: f64,
    interrupt: Option<String>,
}
pub struct LeaseControl {
    store: Arc<dyn Authority>,
    holder: String,
    state: Mutex<State>,
}
impl LeaseControl {
    pub fn holder(&self) -> &str {
        &self.holder
    }
    pub fn is_owned(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|s| !s.stopped && self.store.now() < s.deadline)
    }
    pub fn is_turn_active(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|s| s.active && !s.stopped && self.store.now() < s.deadline)
    }
    pub fn stop_refresher(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active = false;
        state.stopped = true;
    }
    pub fn commit_liveness_abort(&self, snapshot: Activity, message: &str) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.stopped
            || !state.active
            || !self.store.interrupt(&self.holder, message, Some(snapshot))
        {
            return false;
        }
        state.interrupt = Some(message.into());
        state.stopped = true;
        state.active = false;
        true
    }
    /// The scheduler receives a weak reference; false terminates the timer.
    pub fn refresh_tick(&self, current_session: &str, interval: f64) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.stopped || !state.active {
            return false;
        }
        let now = self.store.now();
        let patience = (state.deadline - now - 2.).min(20.);
        let result = if now.is_finite() && patience > 0. && !current_session.is_empty() {
            self.store
                .refresh(current_session, &self.holder, LEASE_TTL_SECONDS, patience)
        } else {
            Err(LeaseError::Lost)
        };
        let message = match result {
            Ok(true) if self.store.now() < now + LEASE_TTL_SECONDS => {
                state.deadline = now + LEASE_TTL_SECONDS;
                return true;
            }
            Err(LeaseError::Busy)
                if interval > 0. && self.store.now() + interval + 2. < state.deadline =>
            {
                return true
            }
            Ok(false) => "Session turn lease lost. Stopping to protect the transcript.",
            _ => "Session turn lease could not be refreshed. Stopping to protect the transcript.",
        };
        state.stopped = true;
        state.active = false;
        state.interrupt = Some(message.into());
        drop(state);
        self.store.interrupt(&self.holder, message, None);
        false
    }
}
pub struct DurableTurnLease {
    session: String,
    control: Arc<LeaseControl>,
}
impl DurableTurnLease {
    pub fn start(&self) -> Result<std::sync::Weak<LeaseControl>, LeaseError> {
        let mut state = self.control.state.lock().map_err(|_| LeaseError::Lost)?;
        let now = self.control.store.now();
        if state.stopped || state.active || !now.is_finite() || now >= state.deadline {
            return Err(LeaseError::Lost);
        }
        state.active = true;
        Ok(Arc::downgrade(&self.control))
    }
    pub fn control(&self) -> &LeaseControl {
        &self.control
    }
    pub fn release(self) {
        drop(self);
    }
}
impl Drop for DurableTurnLease {
    fn drop(&mut self) {
        let c = &self.control;
        c.stop_refresher();
        let (deadline, interrupt) = {
            let mut state = c.state.lock().unwrap_or_else(|e| e.into_inner());
            (state.deadline, state.interrupt.take())
        };
        if let Some(msg) = interrupt {
            c.store.clear_matching_interrupt(&c.holder, &msg);
        }
        if c.store.release(&self.session, &c.holder).is_err() && c.store.now() < deadline {
            c.store
                .retry_release(&self.session, &c.holder, 1., deadline);
        }
    }
}
pub struct TurnLeaseAdmission {
    pub session_id: String,
    pub history: Vec<Value>,
    pub lease: Option<DurableTurnLease>,
    pub early_result: Option<Value>,
    pub input_already_stored: bool,
}
fn tail_start(rows: &[Value]) -> usize {
    rows.iter()
        .rposition(|m| m["role"] != "tool")
        .map_or(0, |i| i + 1)
}
fn refresh_orphans(history: &mut Vec<Value>, loaded: &[Value]) {
    let start = tail_start(history);
    if start == 0 {
        return;
    }
    let owner = &history[start - 1];
    if owner["role"] != "assistant" {
        return;
    }
    let uid = owner["message_uid"].as_str().filter(|s| !s.is_empty());
    let mut hits = loaded.iter().enumerate().filter(|(_, m)| {
        m["role"] == "assistant"
            && match uid {
                Some(v) => m["message_uid"] == v,
                None => owner["_row_id"].is_i64() && m["_row_id"] == owner["_row_id"],
            }
    });
    let Some((i, _)) = hits.next() else { return };
    if hits.next().is_some() {
        return;
    }
    let end = i
        + 1
        + loaded[i + 1..]
            .iter()
            .take_while(|m| m["role"] == "tool")
            .count();
    let real = |rows: &[Value]| {
        rows.iter()
            .filter(|m| m["_projected_orphan"] != true)
            .count()
    };
    if real(&loaded[i + 1..end]) > real(&history[start..]) {
        history.truncate(start - 1);
        history.extend_from_slice(&loaded[i..end]);
    }
}
/// adoption must have been taken from this turn's pending input, not a stale prior attempt.
pub fn admit_durable_turn_lease(
    store: Option<Arc<dyn Authority>>,
    session: &str,
    holder: &str,
    history: Vec<Value>,
    adoption: Option<&[Value]>,
) -> Result<TurnLeaseAdmission, LeaseError> {
    let mut out = TurnLeaseAdmission {
        session_id: session.into(),
        history,
        lease: None,
        early_result: None,
        input_already_stored: false,
    };
    let Some(store) = store.filter(|_| !session.is_empty()) else {
        return Ok(out);
    };
    if holder.is_empty() {
        return Err(LeaseError::InvalidIdentity);
    }
    let floor = store.now();
    if !floor.is_finite() {
        return Err(LeaseError::Store);
    }
    let acquired = store.acquire(session, holder, LEASE_TTL_SECONDS, LEASE_WAIT_SECONDS)?;
    let (deadline, contended) = match acquired {
        Acquisition::Acquired {
            expires_at,
            contended,
        } => (
            expires_at
                .filter(|v| v.is_finite())
                .unwrap_or(floor + LEASE_TTL_SECONDS),
            contended,
        ),
        refused => {
            if let Some(rows) = adoption {
                out.history.extend_from_slice(rows);
                out.input_already_stored = true;
            }
            let mut early = json!({"messages":out.history,"api_calls":0,"completed":false});
            if let Acquisition::Interrupted {
                hard,
                waited,
                message,
            } = refused
            {
                early["interrupted"] = json!(true);
                early["final_response"] = json!(if waited {
                    "Stopped waiting for another Amateras process. Your message was not processed."
                } else {
                    STOPPED_BEFORE_START
                });
                if hard {
                    early["_hard_interrupted"] = json!(true);
                }
                if hard && !waited {
                    early["turn_exit_reason"] = json!(STOPPED_BEFORE_START_EXIT);
                    early["agent_persisted"] = json!(false);
                }
                if let Some(msg) = message {
                    early["interrupt_message"] = json!(msg);
                }
            } else {
                early["failed"] = json!(true);
                early["failure_reason"] = json!("session_busy");
                early["error"] = json!(format!("session_turn_lease_timeout:{session}"));
                early["failure_retryable"] = json!(adoption.is_none());
                early["final_response"]=json!("Another Amateras process kept this session busy too long. Your message was not processed.");
            }
            out.early_result = Some(early);
            return Ok(out);
        }
    };
    let lease = DurableTurnLease {
        session: session.into(),
        control: Arc::new(LeaseControl {
            store: store.clone(),
            holder: holder.into(),
            state: Mutex::new(State {
                deadline,
                active: false,
                stopped: false,
                interrupt: None,
            }),
        }),
    };
    let reload = contended || adoption.is_some();
    let stale = out.history[tail_start(&out.history)..]
        .iter()
        .any(|m| m["_projected_orphan"] == true && m["tool_call_id"].is_string());
    if reload || stale {
        let durable = store.durable_session(session).ok();
        let mut loaded = Vec::new();
        if durable != Some(false) {
            if reload {
                let target = store.resume_target(session)?;
                if !target.is_empty() {
                    out.session_id = target;
                }
            }
            loaded = store.reload(&out.session_id, adoption.is_none())?;
        }
        if let Some(rows) = adoption {
            if out.session_id != session
                || rows.is_empty()
                || !store.adopt_unanswered(session, rows, &mut loaded)
            {
                out.early_result = Some(
                    json!({"messages":loaded,"api_calls":0,"completed":false,"failed":true,
                    "final_response":"The conversation changed before the retry. No message was sent.",
                    "error":"stale_turn_retry","failure_reason":"stale_turn_retry","failure_retryable":false}),
                );
                return Ok(out);
            }
        }
        if reload && (durable == Some(true) || !loaded.is_empty() || adoption.is_some()) {
            loaded.extend(
                out.history
                    .into_iter()
                    .filter(|m| m[DEFERRED_INPUT] == true && m.get("_row_id").is_none()),
            );
            out.history = loaded;
        } else if stale {
            refresh_orphans(&mut out.history, &loaded);
        }
    }
    if !lease.control().is_owned() {
        return Err(LeaseError::Lost);
    }
    out.lease = Some(lease);
    Ok(out)
}
pub fn carry_unadmitted_user_message(result: &mut Value, input: &Value, options: &Value) {
    let hard = result
        .as_object_mut()
        .and_then(|m| m.remove("_hard_interrupted"))
        == Some(Value::Bool(true));
    if hard || result["interrupted"] != true || input.is_null() || input == "" {
        return;
    }
    let stored = options
        .get("persist_user_message")
        .filter(|v| !v.is_null() && (!input.is_array() || v.is_array()))
        .unwrap_or(input);
    let mut row = json!({"role":"user","content":stored,(DEFERRED_INPUT):true});
    if input.is_string() && stored != input {
        row["api_content"] = input.clone();
    }
    for (from, to) in [
        ("persist_user_timestamp", "timestamp"),
        ("persist_user_display_kind", "display_kind"),
        ("persist_user_display_metadata", "display_metadata"),
        ("persist_user_platform_id", "platform_message_id"),
    ] {
        if let Some(v) = options.get(from).filter(|v| !v.is_null()) {
            row[to] = v.clone();
        }
    }
    if let Some(rows) = result.get_mut("messages").and_then(Value::as_array_mut) {
        rows.push(row);
    }
}

crate::native::inputs::fields! {
    Msg {
        tool_call_id,
    }
}

pub const REFRESH_WRITE_PATIENCE_S: f64 = 20.0;
pub const REFRESH_EXPIRY_MARGIN_S: f64 = 2.0;
pub const RELEASE_RETRY_S: f64 = 1.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    EarlyResult {
        interrupted,
    }
}

crate::native::inputs::required! {
    EarlyResult {
        messages,
    }
    Msg {
        tool_call_id,
    }
    TaskContext {
        platform,
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Owner {
        role,
        row_id ["_row_id"],
    }
}

crate::native::inputs::edits! {
    EarlyResult {
        pop_hard_interrupted remove ["_hard_interrupted"] => false,
    }
}

crate::native::inputs::assign! {
    DeferredUser {
        set_api_content ["api_content"],
        set_display_kind ["display_kind"],
        set_display_metadata ["display_metadata"],
        set_platform_message_id ["platform_message_id"],
    }
    Result {
        set_hard_interrupted ["_hard_interrupted"] => true,
        set_interrupt_message ["interrupt_message"],
    }
    TaskContext {
        set_session_id ["session_id"],
    }
}

crate::native::inputs::checks! {
    Owner {
        role_is_assistant ["role"] eq => "assistant",
    }
}
