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
pub struct StreamingWaitMonitor {
    pub model: String,
    pub stale: f64,
    pub lifetime: f64,
    current: u64,
    started: f64,
    last_chunk: f64,
    last_heartbeat: f64,
    seen: bool,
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
            current: 1,
            started: now,
            last_chunk: now,
            last_heartbeat: now,
            seen: false,
            released: false,
            kills: 0,
            done: false,
            notice: WaitNoticeState::default(),
            shown: false,
            held: BTreeMap::new(),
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
            let watchdog = self
                .stale
                .is_finite()
                .then_some(("stream stale", self.stale - silence));
            if silence >= 60. && self.notice.should_emit(phase, watchdog) {
                events.push(Notice(wait_notice_text(
                    &self.model,
                    silence,
                    phase,
                    watchdog,
                )));
                self.shown = true;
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

#[cfg(test)]
mod stream_wait_tests {
    use super::*;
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
