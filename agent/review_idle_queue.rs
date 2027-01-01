use super::review_signals::ReviewSignals;
use std::collections::BTreeMap;
#[derive(Default)]
pub struct Queue {
    live: usize,
    quiet_since: Option<u64>,
    sequence: u64,
    pending: BTreeMap<String, Pending>,
}
struct Pending {
    at: u64,
    seq: u64,
    max_age: u64,
    signals: ReviewSignals,
}
impl Queue {
    pub fn note_turn_started(&mut self) {
        self.live += 1;
        self.quiet_since = None
    }
    pub fn note_turn_finished(&mut self, now: u64) {
        if self.live > 0 {
            self.live -= 1;
            if self.live == 0 {
                self.quiet_since = Some(now)
            }
        }
    }
    pub fn quiet_period(&self, now: u64) -> Option<u64> {
        now.checked_sub(self.quiet_since?)
    }
    pub fn enqueue(&mut self, session: &str, now: u64, max_age: u64, signals: ReviewSignals) {
        if session.is_empty() || (!signals.memory && !signals.skills) {
            return;
        }
        self.sequence = self.sequence.saturating_add(1);
        let item = self.pending.entry(session.into()).or_insert(Pending {
            at: now,
            seq: self.sequence,
            max_age,
            signals,
        });
        item.signals.memory |= signals.memory;
        item.signals.skills |= signals.skills;
        item.max_age = max_age
    }
    pub fn discard(&mut self, session: &str) {
        self.pending.remove(session);
    }
    pub fn pop(&mut self, now: u64, idle: bool) -> Option<(String, ReviewSignals)> {
        let ready = idle && self.quiet_period(now).is_some_and(|s| s >= 15);
        let aged = |p: &Pending| now.saturating_sub(p.at) >= p.max_age;
        let key = self
            .pending
            .iter()
            .filter(|(_, p)| ready || aged(p))
            .min_by_key(|(_, p)| (!aged(p), p.at, p.seq))?
            .0
            .clone();
        self.pending.remove(&key).map(|p| (key, p.signals))
    }
}

crate::native::inputs::fields! {
    Kwargs {
        requeue_attempts ["_requeue_attempts"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        base_url => "",
    }
}

pub const IDLE_SETTLE_S: f64 = 15.0;
pub const POLL_INTERVAL_S: f64 = 5.0;
pub const MAX_AGE_DEFAULT_S: f64 = 30.0 * 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        base_url,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        requeue_attempts ["_requeue_attempts"] => 0,
    }
}
