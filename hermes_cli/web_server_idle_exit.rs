//! WebSocket liveness and idle retirement for explicitly isolated local backends.
use super::{backend_retirement::RETIREMENT, web_server_idle_loop::IdleServer};
use crate::cron::scheduler::RunningJobs;
use serde_json::Value;
use std::{
    io,
    path::Path,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const DEFAULT_IDLE_GRACE_S: u64 = 900;
pub const TUNNEL_WS_PING_INTERVAL_S: u64 = 60;
pub const TUNNEL_WS_PING_TIMEOUT_S: u64 = 600;

pub struct IdleClientTracker(Mutex<(usize, Instant)>);

impl Default for IdleClientTracker {
    fn default() -> Self {
        Self(Mutex::new((0, Instant::now())))
    }
}

impl IdleClientTracker {
    pub fn on_open(&self) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.0 += 1;
        state.1 = Instant::now();
    }

    pub fn on_close(&self) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = state.0.saturating_sub(1);
        state.1 = Instant::now();
    }

    pub fn live_count(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).0
    }

    pub fn idle_for(&self) -> Duration {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.0 == 0 {
            state.1.elapsed()
        } else {
            Duration::ZERO
        }
    }

    /// Hold the scope through disconnect, including early returns and cancelled tasks.
    pub fn scope(&self, kind: &str) -> SocketScope<'_> {
        SocketScope {
            tracker: self,
            websocket: kind == "websocket",
            accepted: false,
        }
    }
}

pub struct SocketScope<'a> {
    tracker: &'a IdleClientTracker,
    websocket: bool,
    accepted: bool,
}

impl SocketScope<'_> {
    pub fn on_send(&mut self, event: &str) {
        if self.websocket && event == "websocket.accept" && !self.accepted {
            self.tracker.on_open();
            self.accepted = true;
        }
    }
}

impl Drop for SocketScope<'_> {
    fn drop(&mut self) {
        if self.accepted {
            self.tracker.on_close();
        }
    }
}

fn present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// The host takes a locked snapshot and represents thread handles by their is_alive flags.
pub fn session_work_in_flight(session: &Value) -> bool {
    [
        "running",
        "queued_prompt",
        "queued_prompts",
        "_auto_continue_scheduled",
        "_run_thread",
        "_agent_build_thread",
    ]
    .iter()
    .any(|key| present(&session[*key]))
}

pub fn busy_ledger(
    sessions: impl FnOnce() -> Option<Vec<(String, Value)>>,
    delegations: impl FnOnce() -> Option<usize>,
    cron: &RunningJobs,
    home: &Path,
) -> Option<String> {
    if RETIREMENT.active_count() != 0 {
        return Some("retirement_admission".into());
    }
    let mut busy = Vec::new();
    for (id, session) in sessions()? {
        if !session.is_object() {
            return None;
        }
        if session_work_in_flight(&session) {
            busy.push(id);
        }
    }
    if !busy.is_empty() {
        return Some(format!("session:{}", busy.join(",")));
    }
    if delegations()? != 0 {
        return Some("delegation".into());
    }
    let running = std::panic::catch_unwind(|| cron.get_running_job_ids(home)).ok()?;
    let mut jobs: Vec<_> = running.into_iter().collect();
    jobs.sort();
    Some(if jobs.is_empty() {
        String::new()
    } else {
        format!("cron:{}", jobs.join(","))
    })
}

pub fn turn_in_flight(ledger: Option<String>) -> Option<bool> {
    ledger.map(|name| !name.is_empty())
}

pub fn should_exit_idle(
    tracker: &IdleClientTracker,
    grace: Duration,
    probe: impl FnOnce() -> Option<bool>,
) -> bool {
    tracker.live_count() == 0 && tracker.idle_for() >= grace && probe() == Some(false)
}

pub fn start_idle_watchdog(
    server: Arc<IdleServer>,
    tracker: Arc<IdleClientTracker>,
    grace: Duration,
    poll: Duration,
    mut probe: impl FnMut() -> Option<bool> + Send + 'static,
) -> io::Result<JoinHandle<()>> {
    let interval = poll.min((grace / 4).max(Duration::from_millis(500)));
    thread::Builder::new()
        .name("ssh-isolated-idle-watchdog".into())
        .spawn(move || {
            while !server.should_exit() {
                if should_exit_idle(&tracker, grace, &mut probe) {
                    let state = tracker.0.lock().unwrap_or_else(|e| e.into_inner());
                    if state.0 == 0 && state.1.elapsed() >= grace && RETIREMENT.active_count() == 0
                    {
                        server.set_should_exit(true);
                        return;
                    }
                }
                if server.wait_for_exit(interval) {
                    return;
                }
            }
        })
}

crate::native::inputs::fields! {
    Message {
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Scope {
        type_field ["type"],
    }
}

crate::native::inputs::checks! {
    Message {
        type_is_websocket_accept ["type"] eq => "websocket.accept",
    }
    Scope {
        type_is_not_websocket ["type"] ne => "websocket",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_accepted_sockets_hold_the_service_and_unknown_work_blocks_exit() {
        let tracker = IdleClientTracker::default();
        {
            let mut scope = tracker.scope("websocket");
            assert_eq!(tracker.live_count(), 0);
            scope.on_send("websocket.accept");
            scope.on_send("websocket.accept");
            assert_eq!(tracker.live_count(), 1);
            assert!(!should_exit_idle(&tracker, Duration::ZERO, || panic!()));
        }
        assert_eq!(tracker.live_count(), 0);
        assert!(!should_exit_idle(&tracker, Duration::ZERO, || None));
        assert!(should_exit_idle(&tracker, Duration::ZERO, || Some(false)));
        assert!(session_work_in_flight(
            &json!({"queued_prompts":["pending"]})
        ));
        assert!(!session_work_in_flight(&json!({"queued_prompts":[]})));
    }
}
