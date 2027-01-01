//! Attempt-scoped monitoring. The driver executes returned events outside its
//! socket and stream locks. Late chunks cannot refresh a newer attempt.
use super::chat_completion_wait_notice::{wait_notice_text, WaitNoticeState};
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Clone, Debug, PartialEq)]
pub enum MonitorEvent {
    Notice(String),
    Heartbeat,
    Cancel { attempt: u64, reason: &'static str },
    Abandon(u64),
    Interrupted,
}
/// Use a monotonic clock shared across turns of a single agent.
#[derive(Default)]
pub(crate) struct ProbeWindow(Option<std::time::Instant>);
impl ProbeWindow {
    pub(crate) fn reserve(&mut self, now: std::time::Instant) -> bool {
        if self.0.is_some_and(|last| {
            now.saturating_duration_since(last)
                < std::time::Duration::from_secs_f64(
                    super::chat_completion_helpers::STREAM_5XX_PROBE_WINDOW_S,
                )
        }) {
            return false;
        }
        self.0 = Some(now);
        true
    }
}
pub struct StreamingWaitMonitor {
    pub model: String,
    pub stale: f64,
    pub lifetime: f64,
    local_input: bool,
    current: u64,
    started: f64,
    last_chunk: f64,
    last_heartbeat: f64,
    seen: bool,
    reading: super::local_prompt_progress::PromptReadingClock,
    last_reading_notice: Option<f64>,
    released: bool,
    kills: u8,
    done: bool,
    notice: WaitNoticeState,
    shown: bool,
    held: BTreeMap<u64, Value>,
}
impl StreamingWaitMonitor {
    pub fn new(model: String, stale: f64, lifetime: f64, now: f64) -> Self {
        Self {
            model,
            stale,
            lifetime,
            local_input: false,
            current: 1,
            started: now,
            last_chunk: now,
            last_heartbeat: now,
            seen: false,
            reading: super::local_prompt_progress::PromptReadingClock::new(now),
            last_reading_notice: None,
            released: false,
            kills: 0,
            done: false,
            notice: WaitNoticeState::default(),
            shown: false,
            held: BTreeMap::new(),
        }
    }
    pub(crate) fn stdio(stale: f64, lifetime: f64) -> Self {
        Self {
            local_input: true,
            ..Self::new("stdio".into(), stale, lifetime, 0.)
        }
    }
    pub fn attempt(&self) -> u64 {
        self.current
    }
    pub fn release_for_backoff(&mut self) {
        self.released = true;
    }
    pub fn begin_retry(&mut self, now: f64) -> Option<u64> {
        if self.done {
            return None;
        }
        self.current = self.current.checked_add(1)?;
        self.started = now;
        self.last_chunk = now;
        self.last_heartbeat = now;
        self.seen = false;
        self.reading = super::local_prompt_progress::PromptReadingClock::new(now);
        self.last_reading_notice = None;
        self.released = false;
        self.kills = 0;
        self.notice.reset();
        Some(self.current)
    }
    pub fn skip_sleep(&mut self, now: f64, slept: f64) {
        if slept > 0. {
            self.last_chunk = (self.last_chunk + slept).min(now);
            self.last_heartbeat = (self.last_heartbeat + slept).min(now);
        }
    }
    /// Only advancing prompt counters refresh the stale clock. A request's
    /// lifetime is independent from the number of incoming progress frames.
    pub(crate) fn accept_reading(&mut self, now: f64, progress: &Value) -> Option<String> {
        if self.seen || self.done || self.released || self.kills != 0 {
            return None;
        }
        self.reading.tick(progress, now)?;
        self.last_chunk = now;
        if self.last_reading_notice.is_some_and(|at| now - at < 1.) {
            return None;
        }
        self.last_reading_notice = Some(now);
        Some(
            match super::local_prompt_progress::prompt_progress_percent(progress) {
                Some(pct) => format!("Reading prompt ({pct}%)"),
                None => "Reading prompt…".to_owned(),
            },
        )
    }
    pub fn accept(&mut self, attempt: u64, now: f64, chunk: &Value, progress: bool) -> bool {
        if self.done || attempt != self.current || self.released || self.kills != 0 {
            return false;
        }
        if progress {
            self.last_chunk = now;
            self.seen = true;
        } else if chunk["error_type"].is_null() && chunk["error_message"].is_null() {
            let usage = &chunk["usage"];
            let counts = [
                "prompt_tokens",
                "completion_tokens",
                "total_tokens",
                "input_tokens",
                "output_tokens",
            ]
            .iter()
            .any(|&k| usage[k].is_number());
            if let Some(choices) = chunk["choices"].as_array() {
                let reason = chunk["choices"][0]["finish_reason"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                if counts
                    && (choices.is_empty()
                        || self.held.contains_key(&attempt)
                        || !matches!(reason.as_str(), "" | "null" | "none"))
                {
                    self.held.insert(attempt, usage.clone());
                }
            }
        }
        true
    }
    /// Remove usage already present on the returned response. Remaining
    /// per-attempt counts are delivered just once to the embedding caller.
    pub fn finish(&mut self, returned_usage: bool) -> BTreeMap<u64, Value> {
        self.done = true;
        if returned_usage {
            self.held.remove(&self.current);
        }
        std::mem::take(&mut self.held)
    }
    pub fn poll(&mut self, now: f64, interrupt: bool) -> Vec<MonitorEvent> {
        use MonitorEvent::*;
        let mut events = Vec::new();
        if self.done {
            return events;
        }
        if interrupt {
            self.done = true;
            return vec![
                Cancel {
                    attempt: self.current,
                    reason: "interrupt_abort",
                },
                Interrupted,
            ];
        }
        if self.released {
            return events;
        }
        let silence = (now - self.last_chunk).max(0.);
        if self.shown && silence < 60. {
            events.push(Notice(String::new()));
            self.notice.reset();
            self.shown = false;
        }
        if now - self.last_heartbeat >= 30. {
            self.last_heartbeat = now;
            let phase = if self.seen {
                "post_chunk"
            } else {
                "first_chunk"
            };
            let mut watchdog = self
                .stale
                .is_finite()
                .then_some(("stream stale", self.stale - silence));
            if self.local_input && self.lifetime > 0. {
                let left = self.lifetime - (now - self.started);
                if watchdog.is_none_or(|(_, t)| left < t) {
                    watchdog = Some(("total", left));
                }
            }
            if silence >= 60.
                && watchdog.is_none_or(|(_, left)| left > 0.)
                && self.notice.should_emit(phase, watchdog)
            {
                self.shown = true;
                let text = if self.local_input {
                    super::chat_completion_wait_notice::stdio_notice(silence, self.seen, watchdog)
                } else {
                    wait_notice_text(&self.model, silence, phase, watchdog)
                };
                events.push(Notice(text));
            } else {
                events.push(Heartbeat);
            }
        }
        let lifetime =
            super::stream_max_lifetime::lifetime_exceeded(now - self.started, self.lifetime);
        if silence > self.stale || lifetime {
            self.kills += 1;
            self.last_chunk = now;
            self.started = now;
            self.shown = false;
            self.notice.reset();
            events.push(Cancel {
                attempt: self.current,
                reason: if lifetime {
                    "stream_max_lifetime_kill"
                } else {
                    "stale_stream_kill"
                },
            });
            if self.kills >= 3 {
                self.done = true;
                events.push(Abandon(self.current));
            }
        }
        events
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ProbeReceiptKey {
        attempt: i64,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        partial_tool_names,
    }
}

crate::native::inputs::required! {
    DeltasWereSent {
        yes,
    }
    Held {
        done,
    }
    LastChunkTime {
        t,
    }
    ProviderToolInFlight {
        yes,
    }
    Retired {
        done,
    }
    SentAt {
        t,
    }
    Stamped {
        done,
    }
    State {
        progress,
        t,
    }
    StreamAttemptState {
        cancelled,
        current,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Diag {
        first_chunk_at,
    }
}

crate::native::inputs::assign! {
    Clock {
        set_send ["send"],
    }
    DeltasWereSent {
        set_yes ["yes"] => false,
    }
    FirstDeltaFired {
        set_done ["done"] => false,
    }
    Held {
        set_done ["done"] => true,
    }
    LastChunkTime {
        set_t ["t"],
    }
    Result {
        set_error ["error"],
        set_response ["response"],
    }
    Retired {
        set_done ["done"] => true,
    }
    SentAt {
        set_t ["t"],
    }
    Stamped {
        set_done ["done"] => true,
    }
}

crate::native::inputs::checks! {
    Result {
        has_partial_tool_names ["partial_tool_names"] truthy,
    }
}

#[cfg(test)]
mod stream_wait_tests {
    use super::*;
    #[test]
    fn probe_limits_monotonic_window() {
        use std::time::{Duration, Instant};
        let mut w = super::ProbeWindow::default();
        let start = Instant::now();
        assert!(w.reserve(start));
        assert!(!w.reserve(start + Duration::from_millis(59999)));
        assert!(w.reserve(start + Duration::from_secs(60)));
        assert!(!w.reserve(start));
    }
    #[test]
    fn progress_does_not_reset_lifetime() {
        let mut monitor = StreamingWaitMonitor::new("test".into(), 5., 10., 0.);
        let first = monitor.attempt();
        for now in [4., 8., 10.] {
            assert!(monitor.poll(now, false).is_empty());
            assert!(monitor.accept(first, now, &Value::Null, true));
        }
        assert_eq!(
            monitor.poll(10.1, false),
            [MonitorEvent::Cancel {
                attempt: first,
                reason: "stream_max_lifetime_kill"
            }]
        );
        assert!(!monitor.accept(first, 11., &Value::Null, true));
        let next = monitor.begin_retry(12.).unwrap();
        assert!(!monitor.accept(first, 16., &Value::Null, true));
        assert_eq!(
            monitor.poll(17.1, false),
            [MonitorEvent::Cancel {
                attempt: next,
                reason: "stale_stream_kill"
            }]
        );
    }
    #[test]
    fn usage_without_content_is_not_progress() {
        let mut monitor = StreamingWaitMonitor::new("test".into(), 5., 0., 0.);
        let id = monitor.attempt();
        let frame = serde_json::json!({"choices":[],"usage":{"completion_tokens":3}});
        assert!(monitor.accept(id, 4., &frame, false));
        assert!(matches!(
            monitor.poll(6., false).as_slice(),
            [MonitorEvent::Cancel { .. }]
        ));
        assert_eq!(monitor.finish(false)[&id], frame["usage"]);
        assert!(monitor.finish(false).is_empty());
    }
}

#[cfg(test)]
mod notice_tests {
    use super::{MonitorEvent::*, StreamingWaitMonitor};
    use serde_json::Value;
    #[test]
    fn quiet_heartbeats_then_one_near_timeout_update() {
        let mut m = StreamingWaitMonitor::stdio(135., 0.);
        assert_eq!(m.poll(30., false), [Heartbeat]);
        assert_eq!(
            m.poll(60., false),
            [Notice(
                "Waiting for first reply (60s) — idle timeout in 75s".into()
            )]
        );
        assert_eq!(m.poll(90., false), [Heartbeat]);
        assert_eq!(
            m.poll(120., false),
            [Notice(
                "Still waiting for first reply (120s) — idle timeout in 15s".into()
            )]
        );
        assert!(matches!(
            m.poll(136., false).as_slice(),
            [Cancel {
                reason: "stale_stream_kill",
                ..
            }]
        ));
    }
    #[test]
    fn resumed_input_clears_status_then_total_limit_wins() {
        let mut m = StreamingWaitMonitor::stdio(120., 135.);
        assert!(matches!(m.poll(60., false).as_slice(), [Notice(_)]));
        assert!(m.accept(m.attempt(), 65., &Value::Null, true));
        assert_eq!(m.poll(65., false), [Notice(String::new())]);
        assert_eq!(
            m.poll(125., false),
            [Notice(
                "Still waiting for next chunk (60s) — total timeout in 10s".into()
            )]
        );
    }
    #[test]
    fn no_notice_at_expiry_and_no_local_wording_for_remote() {
        let mut m = StreamingWaitMonitor::stdio(60., 0.);
        assert!(!m.poll(61., false).iter().any(|e| matches!(e, Notice(_))));
        let mut remote = StreamingWaitMonitor::new("remote".into(), 120., 0., 0.);
        assert!(
            matches!(remote.poll(60.,false).as_slice(),[Notice(s)] if s.contains("auto-reconnect: stream stale watchdog in 60s"))
        );
    }
}

#[cfg(test)]
mod prompt_reading_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reading_advances_but_stalls_and_retries_are_separate() {
        let mut monitor = StreamingWaitMonitor::stdio(5., 60.);
        let p = json!({"processed":1,"total":4});
        assert_eq!(
            monitor.accept_reading(3., &p).as_deref(),
            Some("Reading prompt (25%)")
        );
        assert_eq!(monitor.accept_reading(4., &p), None);
        assert!(monitor.poll(7., false).is_empty());
        assert!(monitor
            .poll(9., false)
            .iter()
            .any(|v| matches!(v, MonitorEvent::Cancel { .. })));
        assert!(monitor.accept_reading(9.1, &p).is_none());
        monitor.begin_retry(10.).unwrap();
        assert!(monitor.accept_reading(11., &p).is_some());
        monitor.accept(monitor.attempt(), 12., &Value::Null, true);
        assert!(monitor
            .accept_reading(15., &json!({"processed":2}))
            .is_none());
    }
    #[test]
    fn reading_never_moves_total_deadline() {
        let mut monitor = StreamingWaitMonitor::stdio(5., 10.);
        for n in 1..10 {
            monitor.accept_reading(n as f64, &json!({"processed":n}));
        }
        assert!(monitor.poll(11., false).iter().any(|v| matches!(
            v,
            MonitorEvent::Cancel {
                reason: "stream_max_lifetime_kill",
                ..
            }
        )));
    }
}
