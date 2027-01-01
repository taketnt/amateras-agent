//! Bound pre-agent setup separately from execution. Durable cleanup runs on the local setup pool.
use super::{
    bot_peer_notices::automatic_notices_allowed,
    session_results::record_unexecuted_failure,
    session_state::TurnState,
    turn_executor::ExecutorError,
    turn_setup_io::{GatewayPool, GatewayPools},
};
use serde_json::{json, Map, Value};
use std::{
    future::{poll_fn, Future},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, Weak,
    },
    task::{Poll, Waker},
    time::{Duration, Instant},
};
pub const STOP_GRACE_S: f64 = 3.0;
pub const DURABLE_CLEANUP_WAIT_S: f64 = 0.5;
pub const DURABLE_CLEANUP_ATTEMPTS: usize = 3;
pub const STOPPED_BEFORE_START: &str =
    "Stopped before this turn started. Your message was not processed.";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupEnd {
    Timeout,
    Stopped { notice: bool },
}
pub fn end_if_stopped(
    key: &str,
    current: i64,
    generation: i64,
    claim: Option<(&str, i64)>,
    pending_stop: Option<(&str, i64)>,
) -> Result<(), SetupEnd> {
    if !key.is_empty() && current > generation {
        return Err(SetupEnd::Stopped { notice: false });
    }
    if claim.is_some() && claim == pending_stop {
        return Err(SetupEnd::Stopped { notice: true });
    }
    Ok(())
}
struct State {
    active: bool,
    timeout: Option<Instant>,
    stop: Option<Instant>,
    waker: Option<Waker>,
}
pub struct SetupGuard(Arc<Mutex<State>>);
impl Drop for SetupGuard {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.lock() {
            s.active = false;
            s.waker = None
        }
    }
}
pub fn preagent_setup_guard(turn: &mut TurnState, timeout_seconds: Option<f64>) -> SetupGuard {
    let seconds = timeout_seconds.filter(|v| v.is_finite()).unwrap_or(1800.0);
    let timeout = if seconds > 0.0 {
        Duration::try_from_secs_f64(seconds)
            .ok()
            .and_then(|t| Instant::now().checked_add(t))
    } else {
        None
    };
    let state = Arc::new(Mutex::new(State {
        active: true,
        timeout,
        stop: None,
        waker: None,
    }));
    let weak = Arc::downgrade(&state);
    turn.setup_stop = Some(Box::new(move || {
        let Some(state) = weak.upgrade() else {
            return false;
        };
        let Ok(mut s) = state.lock() else {
            return false;
        };
        if !s.active {
            return false;
        }
        s.stop
            .get_or_insert_with(|| Instant::now() + Duration::from_secs_f64(STOP_GRACE_S));
        let waker = s.waker.take();
        drop(s);
        if let Some(w) = waker {
            w.wake()
        }
        true
    }));
    SetupGuard(state)
}
pub fn cancel_preagent_setup(turn: &TurnState) -> bool {
    turn.setup_stop.as_ref().is_some_and(|stop| stop())
}
impl SetupGuard {
    fn check(
        &self,
        now: Instant,
        waker: &Waker,
        finished: bool,
    ) -> Result<Option<Instant>, SetupEnd> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.active = !finished;
        let due = s.timeout.into_iter().chain(s.stop).min();
        if due.is_some_and(|t| now >= t) {
            s.active = false;
            return Err(if due == s.timeout {
                SetupEnd::Timeout
            } else {
                SetupEnd::Stopped { notice: false }
            });
        }
        s.waker = (!finished).then(|| waker.clone());
        Ok(due)
    }
}
/// Poll resolve, prepare and hooks on the caller's task. The host timer wakes this task at the deadline.
pub async fn run_preagent_setup<T>(
    guard: SetupGuard,
    setup: impl Future<Output = T>,
    mut arm_timer: impl FnMut(Instant, Waker),
    check_current: impl Fn() -> Result<(), SetupEnd>,
) -> Result<T, SetupEnd> {
    let mut setup = std::pin::pin!(setup);
    poll_fn(move |cx| {
        let due = guard.check(Instant::now(), cx.waker(), false)?;
        if let Some(t) = due {
            arm_timer(t, cx.waker().clone())
        }
        match setup.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(value) => {
                guard.check(Instant::now(), cx.waker(), true)?;
                check_current()?;
                Poll::Ready(Ok(value))
            }
        }
    })
    .await
}
pub fn start_hook_context(source: &Value, session_id: &str, message: &str) -> Value {
    let field = |key: &str| source[key].as_str().unwrap_or("");
    json!({"platform":field("platform"),"user_id":source["user_id"],"chat_id":field("chat_id"),"thread_id":field("thread_id"),"chat_type":field("chat_type"),"session_id":session_id,"message":message.chars().take(500).collect::<String>()})
}
pub fn finish_ended_setup(
    end: SetupEnd,
    event: &mut Value,
    entry: Option<&Value>,
    source: &Value,
    capture: &mut Map<String, Value>,
    timeout_notice: &str,
    mut retain_message: impl FnMut(&str, &str, bool),
) -> Option<String> {
    event["_setup_ended"] = json!(true);
    event["_ended_setup_entry"] = entry.cloned().unwrap_or(Value::Null);
    let stopped = matches!(end, SetupEnd::Stopped { .. });
    if stopped {
        capture.insert(
            "result".into(),
            json!({"final_response":"","messages":[],"interrupted":true}),
        );
    } else {
        record_unexecuted_failure(capture, timeout_notice, None, None)
    }
    if let Some(id) = entry
        .and_then(|v| v["session_id"].as_str())
        .filter(|s| !s.is_empty())
    {
        retain_message(
            id,
            if stopped {
                STOPPED_BEFORE_START
            } else {
                timeout_notice
            },
            stopped,
        )
    }
    match end {
        SetupEnd::Stopped { notice } => {
            (notice || source["platform"] == "local").then(|| STOPPED_BEFORE_START.to_owned())
        }
        SetupEnd::Timeout => automatic_notices_allowed(source).then(|| timeout_notice.to_owned()),
    }
}
pub fn pending_setup_busy_notice(
    turn: &mut TurnState,
    source: &Value,
    agent_pending: bool,
    enabled: bool,
    stall_timeout: f64,
    now: f64,
) -> Option<u64> {
    let age = now - turn.started_ts;
    if !enabled
        || !agent_pending
        || !automatic_notices_allowed(source)
        || !stall_timeout.is_finite()
        || stall_timeout <= 0.0
        || turn.started_ts <= 0.0
        || !age.is_finite()
        || age < stall_timeout
        || now - turn.busy_ack_ts < 30.0
    {
        return None;
    }
    turn.busy_ack_ts = now;
    Some(((age / 60.0) as u64).max(1))
}

/// Process-local handle. Never serialize the marker into a gateway event.
pub struct ActiveTurnMarker {
    pub session_key: String,
    pub token: String,
    cancel: Arc<AtomicBool>,
}
impl ActiveTurnMarker {
    pub fn pending(key: &str, unique_token: &str, private: bool) -> Option<Self> {
        if private || key.is_empty() || unique_token.is_empty() {
            return None;
        }
        Some(Self {
            session_key: key.into(),
            token: unique_token.into(),
            cancel: Arc::new(AtomicBool::new(false)),
        })
    }
    pub fn signal_turn_marker_cancel(&self) {
        self.cancel.store(true, Ordering::Release)
    }
    pub fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }
    /// The storage CAS must check expected session and cancel flag, compensating a late commit.
    pub fn mark_durable_active_turn<E>(
        &mut self,
        expected_id: Option<&str>,
        unsaved_touch: &mut Option<String>,
        write: impl FnOnce(&str, &str, Option<&str>, &AtomicBool) -> Result<Option<String>, E>,
    ) -> Result<bool, E> {
        if self.cancel.load(Ordering::Acquire) {
            return Ok(false);
        }
        let token = write(&self.session_key, &self.token, expected_id, &self.cancel)?;
        let Some(token) = token.filter(|v| !v.is_empty()) else {
            return Ok(false);
        };
        self.token = token;
        if unsaved_touch.as_deref() == Some(self.session_key.as_str()) {
            *unsaved_touch = None
        }
        Ok(!self.cancel.load(Ordering::Acquire))
    }
}
pub fn save_unsaved_touch<E>(
    key: &mut Option<String>,
    save: impl FnOnce(&str) -> Result<(), E>,
) -> Result<(), E> {
    if let Some(s) = key.as_deref().filter(|s| !s.is_empty()) {
        save(s)?;
        *key = None
    }
    Ok(())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanupKind {
    Token,
    Stop { target: String, clear_resume: bool },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DurableCleanupKey {
    pub kind: CleanupKind,
    pub session_key: String,
    pub expected_token: Option<String>,
}
impl DurableCleanupKey {
    pub fn covers(&self, other: &Self) -> bool {
        if self == other {
            return true;
        }
        if self.session_key != other.session_key
            || self.expected_token.as_deref().is_none_or(str::is_empty)
            || self.expected_token != other.expected_token
        {
            return false;
        }
        matches!(other.kind, CleanupKind::Token)
            || matches!(
                (&self.kind, &other.kind),
                (
                    CleanupKind::Token,
                    CleanupKind::Stop {
                        clear_resume: false,
                        ..
                    }
                )
            )
    }
}
pub struct CleanupTask {
    result: Mutex<Option<bool>>,
    ready: Condvar,
    wedged: AtomicBool,
}
struct OnExit(Arc<CleanupTask>, bool);
impl Drop for OnExit {
    fn drop(&mut self) {
        *self.0.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.1);
        self.0.ready.notify_all()
    }
}
#[derive(Default)]
pub struct DurableCleanups(Vec<(DurableCleanupKey, Weak<CleanupTask>)>);
impl DurableCleanups {
    pub fn schedule_durable_cleanup<E>(
        &mut self,
        pools: &GatewayPools,
        key: DurableCleanupKey,
        mut attempt: impl FnMut(&DurableCleanupKey) -> Result<bool, E> + Send + 'static,
    ) -> Result<Arc<CleanupTask>, ExecutorError> {
        self.0.retain(|(_, w)| {
            w.upgrade()
                .is_some_and(|t| t.result.lock().is_ok_and(|r| r.is_none()))
        });
        for (candidate, w) in &self.0 {
            if candidate.covers(&key) {
                if let Some(task) = w.upgrade() {
                    if task.result.lock().is_ok_and(|v| v.is_none()) {
                        return Ok(task);
                    }
                }
            }
        }
        let task = Arc::new(CleanupTask {
            result: Mutex::new(None),
            ready: Condvar::new(),
            wedged: AtomicBool::new(false),
        });
        let mut end = OnExit(task.clone(), false);
        let target = key.clone();
        let _task = pools.run_pool_io(GatewayPool::Setup, move || {
            for _ in 0..DURABLE_CLEANUP_ATTEMPTS {
                if let Ok(done) = attempt(&target) {
                    end.1 = done;
                    break;
                }
            }
            drop(end);
        })?;
        self.0.push((key, Arc::downgrade(&task)));
        Ok(task)
    }
    pub fn run_bounded_durable_cleanup<E>(
        &mut self,
        pools: &GatewayPools,
        key: DurableCleanupKey,
        attempt: impl FnMut(&DurableCleanupKey) -> Result<bool, E> + Send + 'static,
    ) -> Result<(bool, bool), ExecutorError> {
        let task = self.schedule_durable_cleanup(pools, key, attempt)?;
        Ok(await_bounded_durable_cleanup(&task))
    }
}
pub fn await_bounded_durable_cleanup(task: &CleanupTask) -> (bool, bool) {
    if task.wedged.load(Ordering::Acquire) {
        return (false, false);
    }
    let guard = task.result.lock().unwrap_or_else(|e| e.into_inner());
    let (state, _) = task
        .ready
        .wait_timeout_while(
            guard,
            Duration::from_secs_f64(DURABLE_CLEANUP_WAIT_S),
            |v| v.is_none(),
        )
        .unwrap_or_else(|e| e.into_inner());
    if let Some(v) = *state {
        return (true, v);
    }
    task.wedged.store(true, Ordering::Release);
    (false, false)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_GATEWAY_BUSY_ACK_ENABLED",
        InputType::Flag,
        None,
    )]
};

crate::native::failure::named! {
    PreagentSetupTimeout: ["Exception"],
}

crate::native::inputs::assign! {
    Captured {
        set_result ["result"],
    }
}
