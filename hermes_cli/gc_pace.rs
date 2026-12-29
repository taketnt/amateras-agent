//! Threshold policy for a host with a generational collector. Rust itself has no GC.
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        LazyLock, OnceLock,
    },
    time::Instant,
};

pub const STREAM_PAUSE_SECONDS: f64 = 0.5;
pub const DEFERRED_FULL_AFTER: u64 = 100;
pub type Thresholds = [u64; 3];

pub static PACE: LazyLock<FullCollectionPace> = LazyLock::new(FullCollectionPace::default);

pub struct FullCollectionPace {
    start: Instant,
    last: AtomicU64,
    thresholds: OnceLock<(Thresholds, Thresholds)>,
}

impl Default for FullCollectionPace {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            last: AtomicU64::new(0),
            thresholds: OnceLock::new(),
        }
    }
}

impl FullCollectionPace {
    /// The host registers collection_phase once when this returns true.
    pub fn defer_full_collections_while_streaming(
        &self,
        enabled: bool,
        normal: Thresholds,
    ) -> bool {
        let [young, middle, full] = normal;
        if !enabled || young == 0 {
            return false;
        }
        let streaming = [young, middle, full.max(DEFERRED_FULL_AFTER)];
        self.thresholds.set((normal, streaming)).is_ok()
    }

    fn ticks(&self) -> u64 {
        (self.start.elapsed().as_nanos() as u64).saturating_add(1)
    }

    fn paused(now: u64, last: u64) -> bool {
        last == 0 || now.saturating_sub(last) >= 500_000_000
    }

    fn token_at(&self, now: u64) -> Option<Thresholds> {
        let previous = self.last.fetch_max(now, Ordering::Relaxed);
        if Self::paused(now, previous) {
            Some(self.thresholds.get()?.1)
        } else {
            None
        }
    }

    /// Apply a returned threshold immediately, without forcing a collection.
    pub fn note_streaming(&self) -> Option<Thresholds> {
        self.token_at(self.ticks())
    }

    fn phase_at(&self, phase: &str, now: u64) -> Option<Thresholds> {
        if phase != "stop" {
            return None;
        }
        let (normal, streaming) = *self.thresholds.get()?;
        let quiet = Self::paused(now, self.last.load(Ordering::Relaxed));
        Some(if quiet { normal } else { streaming })
    }

    pub fn collection_phase(&self, phase: &str) -> Option<Thresholds> {
        self.phase_at(phase, self.ticks())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_token_after_a_pause_raises_the_threshold() {
        let pace = FullCollectionPace::default();
        let normal = [700, 10, 10];
        assert!(!pace.defer_full_collections_while_streaming(false, normal));
        assert!(!pace.defer_full_collections_while_streaming(true, [0, 10, 10]));
        assert!(pace.defer_full_collections_while_streaming(true, normal));
        assert!(!pace.defer_full_collections_while_streaming(true, normal));
        assert_eq!(pace.phase_at("stop", 1), Some(normal));
        assert_eq!(pace.token_at(1), Some([700, 10, 100]));
        assert_eq!(pace.token_at(2), None);
        assert_eq!(pace.phase_at("start", 4), None);
        assert_eq!(pace.phase_at("stop", 500_000_001), Some([700, 10, 100]));
        assert_eq!(pace.phase_at("stop", 500_000_002), Some(normal));
        assert_eq!(pace.token_at(500_000_002), Some([700, 10, 100]));
    }
}
