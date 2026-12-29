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
            stable,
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_jitter_and_cap() {
        let mut b = RedialBackoff::default();
        assert_eq!(b.next_delay(0.0), Some(0.0));
        assert_eq!(b.next_delay(0.5), Some(5.0));
        assert_eq!(b.next_delay(1.0), Some(20.0));
        for _ in 0..40 {
            b.next_delay(0.5).unwrap();
        }
        assert_eq!(b.window(), 60.0);
        assert_eq!(RedialBackoff::new(-5.0, -1.0, 0.0).window(), 0.0);
    }
    #[test]
    fn stable_reset_before_retry_penalty_and_stale_close() {
        let mut b = RedialBackoff::default();
        b.next_delay(1.0).unwrap();
        b.connection_up(1, 1.0);
        b.connection_up(2, 9.0);
        b.connection_down(1, Some(1013), 61.0);
        assert_eq!(b.attempt, 1);
        b.connection_down(2, Some(1013), 68.9);
        assert_eq!(b.attempt, 2);
        b.connection_up(3, 100.0);
        b.connection_up(3, 155.0);
        b.connection_down(3, Some(1013), 160.0);
        assert_eq!(b.attempt, 1);
        b.connection_up(4, 161.0);
        b.connection_down(4, None, 221.0);
        assert_eq!(b.window(), 5.0);
    }
}
