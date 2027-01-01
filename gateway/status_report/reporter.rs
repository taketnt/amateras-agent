//! Deterministic scheduler. The host owns any timers, sender lease and transport.
use super::{payload::build_report, transport::Outcome};
use serde_json::Value;
use std::collections::BTreeMap;

const BACKOFF: [u64; 6] = [120, 240, 480, 960, 1920, 3600];
pub const BEAT_TIMEOUT_S: u64 = 10;
pub const GOODBYE_TIMEOUT_S: u64 = 3;
pub const STOP_TIMEOUT_S: u64 = 3;
pub const RESUMED_GAP_S: u64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Beat,
    Goodbye,
    Stopping,
}

struct Pending {
    kind: Kind,
    retried: bool,
    body: Option<Vec<u8>>,
}
#[derive(Default)]
pub struct StatusReporter {
    seq: u64,
    due: u64,
    hold: u64,
    quiet: u64,
    last_poll: Option<u64>,
    interval: Option<u64>,
    rejections: usize,
    retry: Option<(u64, Option<Vec<u8>>)>,
    inflight: BTreeMap<u64, Pending>,
    last_goodbye: u64,
    receiver_holds: bool,
    stopping: bool,
    stop_deadline: Option<u64>,
}

impl StatusReporter {
    fn observe(&mut self, now: u64) {
        if let Some(previous) = self.last_poll.replace(now) {
            let delta = previous.saturating_sub(now);
            self.due = self.due.saturating_sub(delta);
            self.hold = self.hold.saturating_sub(delta);
            self.quiet = self.quiet.saturating_sub(delta);
        }
    }
    fn interval(&self, jitter: i8) -> u64 {
        self.interval.unwrap_or(120) * (100 + i16::from(jitter.clamp(-10, 10))) as u64 / 100
    }
    pub fn next_due(&self) -> u64 {
        self.due.max(self.quiet).max(self.hold)
    }

    /// Call only after confirming the sender lease. A goodbye supersedes a beat in flight.
    pub fn begin(&mut self, now: u64, goodbye: bool) -> Option<u64> {
        self.observe(now);
        if self.stopping {
            return None;
        }
        let (seq, pending) = if goodbye {
            if self.receiver_holds {
                return None;
            }
            self.seq = self.seq.checked_add(1)?;
            self.last_goodbye = self.seq;
            self.retry = None;
            self.quiet = now.saturating_add(60);
            self.due = self.quiet;
            (
                self.seq,
                Pending {
                    kind: Kind::Goodbye,
                    retried: false,
                    body: None,
                },
            )
        } else {
            if now < self.next_due() || self.inflight.values().any(|p| p.kind == Kind::Beat) {
                return None;
            }
            if let Some((id, body)) = self.retry.take() {
                (
                    id,
                    Pending {
                        kind: Kind::Beat,
                        retried: true,
                        body,
                    },
                )
            } else {
                self.seq = self.seq.checked_add(1)?;
                (
                    self.seq,
                    Pending {
                        kind: Kind::Beat,
                        retried: false,
                        body: None,
                    },
                )
            }
        };
        self.inflight.insert(seq, pending);
        Some(seq)
    }
    /// A bounded final beat uses the same deadline for lease check, read and completion.
    pub fn begin_stopping(&mut self, now: u64, sender: bool) -> Option<u64> {
        if self.stopping {
            return None;
        }
        self.stopping = true;
        self.retry = None;
        if !sender || self.receiver_holds || now < self.quiet {
            return None;
        }
        self.seq = self.seq.checked_add(1)?;
        self.stop_deadline = Some(now.saturating_add(STOP_TIMEOUT_S));
        self.inflight.insert(
            self.seq,
            Pending {
                kind: Kind::Stopping,
                retried: false,
                body: None,
            },
        );
        Some(self.seq)
    }
    pub fn stop_remaining(&self, now: u64) -> Option<u64> {
        self.stop_deadline?.checked_sub(now).filter(|s| *s > 0)
    }
    /// Reuse the exact first snapshot on the single quick retry.
    pub fn prepare(&mut self, seq: u64, now: u64, boot_id: &str, source: &Value) -> Option<&[u8]> {
        let kind = self.inflight.get(&seq)?.kind;
        match kind {
            Kind::Goodbye if now >= self.quiet || self.stopping => return None,
            Kind::Beat if seq < self.last_goodbye || self.stopping => return None,
            Kind::Stopping => {
                self.stop_remaining(now)?;
            }
            _ => {}
        }
        let pending = self.inflight.get_mut(&seq)?;
        if pending.body.is_none() {
            pending.body = Some(
                build_report(
                    kind == Kind::Goodbye,
                    seq,
                    boot_id,
                    source,
                    kind != Kind::Stopping,
                )
                .ok()?,
            );
        }
        pending.body.as_deref()
    }
    pub fn awake(&mut self) {
        if self.quiet != 0 {
            self.quiet = self.hold;
            self.due = self.hold;
        }
    }
    pub fn resumed(&mut self, previous: u64, now: u64) {
        if now.saturating_sub(previous) >= RESUMED_GAP_S && now < self.quiet {
            self.awake();
        }
    }
    pub fn poll_failed(&mut self, now: u64, jitter: i8) {
        self.due = now.saturating_add(self.interval(jitter)).max(self.quiet);
    }
    pub fn cancel(&mut self, seq: u64) -> bool {
        self.inflight.remove(&seq).is_some()
    }
    fn requested_wait(&mut self, outcome: Outcome, now: u64) -> Option<u64> {
        let wait = match outcome {
            Outcome::Throttled(Some(seconds)) => seconds.min(600),
            Outcome::Rejected => {
                let delay = BACKOFF[self.rejections.min(BACKOFF.len() - 1)];
                self.rejections = self.rejections.saturating_add(1);
                delay
            }
            _ => return None,
        };
        self.hold = self.hold.max(now.saturating_add(wait));
        Some(wait)
    }
    pub fn finish(&mut self, seq: u64, now: u64, outcome: Outcome, jitter_percent: i8) -> bool {
        let Some(pending) = self.inflight.remove(&seq) else {
            return false;
        };
        if pending.kind == Kind::Stopping {
            let on_time = self.stop_remaining(now).is_some();
            self.stop_deadline = None;
            return on_time;
        }
        if self.stopping {
            return false;
        }
        if pending.kind == Kind::Goodbye {
            if self.requested_wait(outcome, now).is_some() {
                self.receiver_holds = true;
                self.quiet = self.quiet.max(self.hold);
                self.due = self.due.max(self.quiet);
            }
            return true;
        }
        if let Outcome::Stored(interval) = outcome {
            self.interval = interval.map(|n| n.clamp(60, 600));
            self.rejections = 0;
        }
        let superseded = seq < self.last_goodbye;
        let asked = self.requested_wait(outcome, now);
        let mut wait = asked.unwrap_or_else(|| self.interval(jitter_percent));
        if outcome == Outcome::Failed && !pending.retried && !superseded {
            wait = 5;
            self.retry = Some((seq, pending.body));
        }
        self.receiver_holds = asked.is_some() || self.hold > now;
        self.due = if superseded && asked.is_none() {
            self.quiet
        } else {
            now.saturating_add(wait).max(self.quiet)
        };
        true
    }
}

pub const INTERVAL_S: f64 = 120.0;
pub const INTERVAL_MIN_S: f64 = 60.0;
pub const INTERVAL_MAX_S: f64 = 600.0;
pub const QUICK_RETRY_S: f64 = 5.0;
pub const RETRY_AFTER_MAX_S: f64 = 600.0;
pub const GOODBYE_QUIET_S: f64 = 60.0;
pub const TICK_S: f64 = 1.0;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn quick_retry_reuses_body_once_and_throttle_without_hint_is_not_failure() {
        let mut r = StatusReporter::default();
        let id = r.begin(10, false).unwrap();
        let body = r
            .prepare(id, 10, "boot", &json!({"version":"v1"}))
            .unwrap()
            .to_vec();
        assert!(r.finish(id, 10, Outcome::Failed, 0));
        assert_eq!(r.begin(14, false), None);
        assert_eq!(r.begin(15, false), Some(id));
        assert_eq!(
            r.prepare(id, 15, "different", &Value::Null).unwrap(),
            body.as_slice()
        );
        assert!(r.finish(id, 15, Outcome::Failed, 0));
        assert_eq!(r.next_due(), 135);
        let id2 = r.begin(135, false).unwrap();
        assert_eq!(id2, id + 1);
        assert!(r.finish(id2, 135, Outcome::Throttled(None), 0));
        assert_eq!(r.next_due(), 255);
    }
    #[test]
    fn goodbye_supersedes_a_late_beat_and_resume_respects_receiver() {
        let mut r = StatusReporter::default();
        let beat = r.begin(10, false).unwrap();
        let bye = r.begin(11, true).unwrap();
        assert!(r.prepare(beat, 12, "b", &Value::Null).is_none());
        assert!(r.finish(bye, 12, Outcome::Throttled(Some(900)), 0));
        assert!(r.finish(beat, 13, Outcome::Failed, 0));
        r.resumed(12, 22);
        assert_eq!(r.next_due(), 612);
        assert!(r.begin(22, true).is_none());
        assert_eq!(r.begin(612, false), Some(bye + 1));
    }
    #[test]
    fn clock_rollback_resume_and_jitter_limits() {
        let mut r = StatusReporter::default();
        let id = r.begin(100, false).unwrap();
        r.finish(id, 100, Outcome::Stored(Some(1)), -100);
        assert_eq!(r.next_due(), 154);
        assert!(r.begin(50, false).is_none());
        assert_eq!(r.next_due(), 104);
        let bye = r.begin(60, true).unwrap();
        r.resumed(60, 65);
        assert!(r.prepare(bye, 65, "b", &Value::Null).is_none());
        r.cancel(bye);
        let next = r.begin(65, false).unwrap();
        r.finish(next, 65, Outcome::Stored(Some(1000)), 100);
        assert_eq!(r.next_due(), 725);
    }
    #[test]
    fn rejection_backoff_caps_then_resets_when_stored() {
        let mut r = StatusReporter::default();
        let mut t = 10;
        for delay in [120, 240, 480, 960, 1920, 3600, 3600] {
            let id = r.begin(t, false).unwrap();
            assert!(r.finish(id, t, Outcome::Rejected, 0));
            assert!(!r.finish(id, t, Outcome::Failed, 0));
            t += delay;
            assert_eq!(r.next_due(), t);
        }
        let id = r.begin(t, false).unwrap();
        r.finish(id, t, Outcome::Stored(None), 0);
        let id = r.begin(t + 120, false).unwrap();
        r.finish(id, t + 120, Outcome::Rejected, 0);
        assert_eq!(r.next_due(), t + 240);
    }
    #[test]
    fn stop_is_one_shot_and_cannot_extend_the_deadline() {
        let mut r = StatusReporter::default();
        let beat = r.begin(10, false).unwrap();
        let stop = r.begin_stopping(11, true).unwrap();
        assert!(stop > beat);
        assert_eq!(r.stop_remaining(13), Some(1));
        let v: Value =
            serde_json::from_slice(r.prepare(stop, 13, "boot", &Value::Null).unwrap()).unwrap();
        assert_eq!(v["status"]["gateway_state"], "draining");
        assert!(r.prepare(stop, 14, "boot", &Value::Null).is_none());
        assert!(!r.finish(stop, 14, Outcome::Stored(None), 0));
        assert!(r.begin_stopping(15, true).is_none());
        assert!(r.begin(1000, false).is_none());
    }
}
