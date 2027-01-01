//! Overlapping human prompts consume a single, bounded wall-clock window per session.
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
pub const HUMAN_WAIT_MARGIN_S: u64 = 60;
pub fn human_wait_ceiling(timeout: Duration, max_safe: Duration) -> Duration {
    timeout
        .saturating_add(Duration::from_secs(HUMAN_WAIT_MARGIN_S))
        .min(max_safe)
}
struct State {
    key: String,
    pending: usize,
    start: Instant,
    completed: Duration,
}
pub struct HumanWait {
    states: Mutex<VecDeque<State>>,
    ceiling: Duration,
}
pub struct Window<'a> {
    wait: &'a HumanWait,
    key: String,
}
impl HumanWait {
    pub fn new(timeout: Duration, max_safe: Duration) -> Self {
        Self {
            states: Mutex::default(),
            ceiling: human_wait_ceiling(timeout, max_safe),
        }
    }
    #[must_use]
    pub fn human_wait_window(&self, key: &str) -> Window<'_> {
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = states.iter_mut().find(|s| s.key == key) {
            if s.pending == 0 {
                s.start = Instant::now();
            }
            s.pending += 1;
        } else {
            while states.len() >= 256 {
                let Some(i) = states.iter().position(|s| s.pending == 0) else {
                    break;
                };
                states.remove(i);
            }
            states.push_back(State {
                key: key.into(),
                pending: 1,
                start: Instant::now(),
                completed: Duration::ZERO,
            });
        }
        Window {
            wait: self,
            key: key.into(),
        }
    }
    pub fn human_wait_seconds(&self, key: &str) -> f64 {
        let states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        states.iter().find(|s| s.key == key).map_or(0.0, |s| {
            s.completed
                .saturating_add(if s.pending > 0 {
                    s.start.elapsed().min(self.ceiling)
                } else {
                    Duration::ZERO
                })
                .as_secs_f64()
        })
    }
}
impl Drop for Window<'_> {
    fn drop(&mut self) {
        let mut states = self.wait.states.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = states.iter_mut().find(|s| s.key == self.key) {
            s.pending = s.pending.saturating_sub(1);
            if s.pending == 0 {
                s.completed = s
                    .completed
                    .saturating_add(s.start.elapsed().min(self.wait.ceiling));
            }
        }
    }
}
pub fn activity_heartbeat<'a>(
    interval: Duration,
    mut touch: impl FnMut() + 'a,
) -> impl FnMut() + 'a {
    let mut last = Instant::now();
    move || {
        if last.elapsed() >= interval {
            touch();
            last = Instant::now();
        }
    }
}

pub const HUMAN_WAIT_MAX_SESSIONS: usize = 256;
