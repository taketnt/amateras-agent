//! One request, one cancellation scope. The transport must check its own
//! token immediately before dispatch and close only this request on abort.
use super::chat_completion_wait_notice::{
    codex_watchdog_deadline, wait_notice_text, Clock, Deadlines, WaitNoticeState,
};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
pub struct RequestScope {
    start: Instant,
    clock: Mutex<Clock>,
    retired: AtomicBool,
}
impl RequestScope {
    pub fn active(&self) -> bool {
        !self.retired.load(Ordering::Acquire)
    }
    fn elapsed(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    fn snapshot(&self) -> Clock {
        *self.clock.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn reconnect(&self) {
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        if self.active() {
            *clock = Clock {
                retry_started: Some(self.elapsed()),
                ..Clock::default()
            };
        }
    }
    pub fn event(&self, progress: bool) {
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        if self.active() {
            let now = self.elapsed();
            clock.last_event = Some(now);
            if progress {
                clock.last_progress = Some(now);
                clock.retry_started = None;
            }
        }
    }
}
pub trait RequestClient: Send + Sync + 'static {
    fn dispatch(&self, request: &Value, scope: &RequestScope) -> Result<Value, String>;
    fn close(&self, reason: &str);
}
pub struct NonStreamRequest {
    pub request: Value,
    pub deadlines: Deadlines,
}
impl NonStreamRequest {
    pub fn run(
        self,
        client: Arc<dyn RequestClient>,
        streak: &mut usize,
        interrupted: impl Fn() -> bool,
        notice: impl FnMut(&str),
    ) -> Result<Value, String> {
        self.run_with_limit(
            client,
            streak,
            super::chat_completion_local::stale_giveup(),
            interrupted,
            notice,
        )
    }

    pub fn run_with_limit(
        self,
        client: Arc<dyn RequestClient>,
        streak: &mut usize,
        limit: i64,
        interrupted: impl Fn() -> bool,
        mut notice: impl FnMut(&str),
    ) -> Result<Value, String> {
        if let Err(err) = super::chat_completion_helpers::check_stale_giveup(*streak, limit) {
            client.close("stale_giveup");
            return Err(err);
        }
        let scope = Arc::new(RequestScope {
            start: Instant::now(),
            clock: Mutex::new(Clock::default()),
            retired: AtomicBool::new(false),
        });
        let worker = client.clone();
        let token = scope.clone();
        let (tx, rx) = mpsc::channel();
        let model = self.request["model"]
            .as_str()
            .unwrap_or("the provider")
            .to_owned();
        let deadlines = self.deadlines;
        let request = self.request;
        if interrupted() {
            client.close("interrupt_abort");
            return Err("interrupted".into());
        }
        if let Err(e) = std::thread::Builder::new()
            .name("nonstream".into())
            .spawn(move || {
                if !token.active() {
                    return;
                }
                let result = worker.dispatch(&request, &token);
                if token.active() {
                    let _ = tx.send(result);
                }
            })
        {
            client.close("spawn_failed");
            return Err(e.to_string());
        }
        let mut notices = WaitNoticeState::default();
        let mut shown = None;
        let mut beat = 30.;
        let (reason, result) = loop {
            let response = rx.recv_timeout(Duration::from_millis(300));
            let elapsed = scope.elapsed();
            let clock = scope.snapshot();
            if let Some((label, deadline)) = deadlines.expired(clock, elapsed) {
                if label == "wall-clock stale" {
                    *streak = streak.saturating_add(1);
                }
                break (
                    label,
                    Err(format!(
                        "Provider {label} timeout after {elapsed:.1}s (limit {deadline:.1}s)"
                    )),
                );
            }
            if interrupted() {
                super::chat_completion_helpers::record_interrupted_provider_wait(
                    streak,
                    elapsed,
                    clock.last_event.is_some(),
                );
                break (
                    "interrupt_abort",
                    Err("Agent interrupted during API call".into()),
                );
            }
            match response {
                Ok(r) => {
                    if r.as_ref().is_ok_and(|v| !v.is_null()) {
                        *streak = 0;
                    }
                    break (
                        if r.is_ok() {
                            "request_complete"
                        } else {
                            "request_error_cleanup"
                        },
                        r,
                    );
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break ("worker_stopped", Err("provider worker stopped".into()))
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let pre = deadlines.progress_timeout > 0.
                && clock.last_event.is_some()
                && clock.last_progress.is_none();
            let at = if pre {
                clock.retry_started
            } else {
                clock.retry_started.or(clock.last_event)
            }
            .unwrap_or(0.);
            if shown.is_some_and(|t| at > t) {
                notice("");
                shown = None;
                notices.reset();
            }
            if elapsed >= beat {
                beat = elapsed + 30.;
                let phase = if pre {
                    "pre_progress"
                } else if clock.retry_started.is_some() {
                    "reconnect"
                } else if clock.last_event.is_some() {
                    "post_event"
                } else {
                    "first_event"
                };
                let watchdog = codex_watchdog_deadline(deadlines, clock, elapsed);
                if elapsed - at >= 60. && notices.should_emit(phase, watchdog) {
                    notice(&wait_notice_text(&model, elapsed - at, phase, watchdog));
                    shown = Some(elapsed);
                }
            }
        };
        scope.retired.store(true, Ordering::Release);
        client.close(reason);
        if shown.is_some() {
            notice("");
        }
        result
    }
}

impl NonStreamRequest {
    pub fn planned(
        request: Value,
        policy: &crate::run_agent::WaitPolicy<'_>,
    ) -> Result<Self, String> {
        let deadlines = Deadlines::for_request(policy, &request)?;
        Ok(Self { request, deadlines })
    }
}

crate::native::inputs::required! {
    Result {
        error,
        response,
    }
}

crate::native::inputs::assign! {
    Result {
        set_error ["error"],
        set_response ["response"],
    }
}
