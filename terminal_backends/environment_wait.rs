//! Opt-in progress accounting. Events never contain arguments or output.
use std::time::{Duration, Instant};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Enter,
    Interrupted,
    Timeout,
    Heartbeat,
    ExceptionExit,
    NaturalExit(i32),
}
#[derive(Debug, Clone, Copy)]
pub struct WaitEvent {
    pub event: Event,
    pub elapsed: Duration,
    pub iterations: u64,
    pub timeout: Duration,
}
pub struct WaitTrace {
    start: Instant,
    last_heartbeat: Instant,
    last_touch: Instant,
    poll: Duration,
    iterations: u64,
    timeout: Duration,
}
impl WaitTrace {
    pub fn new(timeout: Duration) -> Self {
        let now = Instant::now();
        Self {
            start: now,
            last_heartbeat: now,
            last_touch: now,
            poll: Duration::from_millis(2),
            iterations: 0,
            timeout,
        }
    }
    pub fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
    pub fn remaining(&self) -> Duration {
        self.timeout.saturating_sub(self.elapsed())
    }
    pub fn event(&self, event: Event) -> WaitEvent {
        WaitEvent {
            event,
            elapsed: self.elapsed(),
            iterations: self.iterations,
            timeout: self.timeout,
        }
    }
    pub fn next_poll(&mut self) -> Duration {
        self.iterations = self.iterations.saturating_add(1);
        let out = self.poll.min(self.remaining());
        if self.elapsed() >= Duration::from_millis(50) {
            self.poll = (self.poll + self.poll / 2).min(Duration::from_millis(200));
        }
        out
    }
    pub fn heartbeat(&mut self) -> Option<WaitEvent> {
        if self.last_heartbeat.elapsed() < Duration::from_secs(30) {
            return None;
        }
        self.last_heartbeat = Instant::now();
        Some(self.event(Event::Heartbeat))
    }
    pub fn touch_activity_if_due(&mut self, mut callback: impl FnMut(Duration)) {
        if self.last_touch.elapsed() >= Duration::from_secs(10) {
            self.last_touch = Instant::now();
            callback(self.elapsed());
        }
    }
}

pub fn lookup_fmt(key: &str) -> Option<&'static str> {
    match key {
        "ENTER" => Some("timeout=%ss activity_cb=%s initial_interrupt=%s"),
        "INTERRUPT DETECTED" => Some("iter=%d elapsed=%.1fs — killing process group"),
        "TIMEOUT" => Some("iter=%d timeout=%ss"),
        "HEARTBEAT" => Some("iter=%d elapsed=%.0fs interrupt=%s activity_cb=%s%s"),
        "EXCEPTION_EXIT" => {
            Some("iter=%d elapsed=%.1fs — killing subprocess group before re-raise")
        }
        "EXIT (natural)" => Some("iter=%d elapsed=%.1fs returncode=%s"),
        _ => None,
    }
}
