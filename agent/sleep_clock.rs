use std::{
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

/// Monotonic fallback. Hosts with an unbiased interrupt timer can supply its ticks.
pub fn awake_seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}
pub fn awake_seconds_with(unbiased_ticks_100ns: Option<u64>) -> f64 {
    unbiased_ticks_100ns.map_or_else(awake_seconds, |t| t as f64 / 10_000_000.)
}
fn wall_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
pub struct SleepWatch {
    interval: f64,
    wall: f64,
}
impl SleepWatch {
    pub fn new(interval: f64) -> Self {
        Self::at(interval, wall_seconds())
    }
    pub fn at(interval: f64, wall: f64) -> Self {
        Self { interval, wall }
    }
    pub fn slept(&mut self) -> f64 {
        self.slept_at(wall_seconds())
    }
    pub fn slept_at(&mut self, wall: f64) -> f64 {
        let gap = wall - self.wall - self.interval;
        self.wall = wall;
        if gap >= 5. {
            gap
        } else {
            0.
        }
    }
}
pub const SLEEP_THRESHOLD_S: f64 = 5.0;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_and_rollbacks_reset_the_baseline() {
        let mut w = SleepWatch::at(2., 100.);
        assert_eq!(w.slept_at(106.9), 0.);
        assert_eq!(w.slept_at(90.), 0.);
        assert_eq!(w.slept_at(97.), 5.);
        assert_eq!(w.slept_at(99.), 0.);
        assert_eq!(awake_seconds_with(Some(25_000_000)), 2.5);
    }
}
