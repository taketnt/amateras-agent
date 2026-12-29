//! Full-jitter delay arithmetic only. No reconnect worker.
pub const DEFAULT_FIRST_WINDOW_S: f64 = 5.0;
pub const DEFAULT_MAX_WINDOW_S: f64 = 60.0;
pub const DEFAULT_STABLE_AFTER_S: f64 = 60.0;
pub const CLOSE_TRY_AGAIN_LATER: u16 = 1013;
pub struct RedialBackoff {
    first: f64,
    maximum: f64,
    stable: f64,
    up: Option<(u64, f64)>,
    pub attempt: u32,
}
impl Default for RedialBackoff {
    fn default() -> Self {
        Self::new(
            DEFAULT_FIRST_WINDOW_S,
            DEFAULT_MAX_WINDOW_S,
            DEFAULT_STABLE_AFTER_S,
        )
    }
}
impl RedialBackoff {
    pub fn new(first: f64, maximum: f64, stable: f64) -> Self {
        let first = first.max(0.0);
        Self {
            first,
            maximum: maximum.max(first),
            stable: stable.max(0.0),
            up: None,
            attempt: 0,
        }
    }
    pub fn window(&self) -> f64 {
        self.maximum
            .min(self.first * 2f64.powi(self.attempt.min(30) as i32))
    }
    pub fn next_delay(&mut self, uniform: f64) -> Option<f64> {
        if !(0.0..=1.0).contains(&uniform) || !self.window().is_finite() {
            return None;
        }
        let delay = self.window() * uniform;
        self.attempt = self.attempt.saturating_add(1);
        Some(delay)
    }
    pub fn connection_up(&mut self, generation: u64, now: f64) {
        if now.is_finite() && self.up.is_none_or(|(g, _)| g != generation) {
            self.up = Some((generation, now));
        }
    }
    pub fn connection_down(&mut self, generation: u64, code: Option<u16>, now: f64) {
        if let Some((g, start)) = self.up {
            if g != generation {
                return;
            }
            self.up = None;
            if now.is_finite() && now - start >= self.stable {
                self.attempt = 0;
            }
        }
        if code == Some(CLOSE_TRY_AGAIN_LATER) {
            self.attempt = self.attempt.saturating_add(1);
        }
    }
}
