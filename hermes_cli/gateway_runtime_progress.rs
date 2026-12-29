//! Adaptive startup deadline driven by verified process CPU progress.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const MAX_ADAPTIVE_TIMEOUT: f64 = 300.0;
pub const PROGRESS_WINDOW_S: f64 = 15.0;
const MIN_CPU_PER_WINDOW_S: f64 = 0.1;
const LEAD_S: f64 = PROGRESS_WINDOW_S + 5.0;
const SAMPLE_EVERY_S: f64 = 1.0;

pub trait Observations {
    /// Check a held runtime lock and matching live process identity without stale cleanup.
    fn verified_gateway(&self, pid_path: &Path) -> Option<u32>;
    /// Cumulative user and system CPU time, excluding descendants.
    fn cpu_times(&self, pid: u32) -> Option<(f64, f64)>;
}

pub fn starting_owner_pid(
    homes: &[PathBuf],
    child: Option<u32>,
    host: &dyn Observations,
) -> Option<u32> {
    let mut seen = BTreeSet::new();
    homes
        .iter()
        .filter(|p| seen.insert(*p))
        .find_map(|home| {
            host.verified_gateway(&home.join("gateway.pid"))
                .filter(|pid| *pid > 0)
        })
        .or(child.filter(|pid| *pid > 0))
}

pub fn cpu_seconds(pid: u32, host: &dyn Observations) -> Option<f64> {
    let (user, system) = host.cpu_times(pid)?;
    let total = user + system;
    (user >= 0.0 && system >= 0.0 && total.is_finite()).then_some(total)
}

pub struct StartRunway {
    adaptive: bool,
    pub deadline: f64,
    cap: f64,
    window: Option<(u32, f64, f64)>,
    sampled: Option<f64>,
}

impl StartRunway {
    /// All times use seconds on one monotonic clock, supplied by the ensure loop.
    pub fn new(timeout: Option<f64>, default: f64, now: f64) -> Result<Self, &'static str> {
        let seconds = timeout.unwrap_or(default);
        let cap = now + seconds.max(MAX_ADAPTIVE_TIMEOUT);
        if !seconds.is_finite() || seconds <= 0.0 || !cap.is_finite() {
            return Err("timeout must be finite and positive");
        }
        Ok(Self {
            adaptive: timeout.is_none(),
            deadline: now + seconds,
            cap,
            window: None,
            sampled: None,
        })
    }

    pub fn extend(
        &mut self,
        now: f64,
        homes: &[PathBuf],
        child: Option<u32>,
        host: &dyn Observations,
    ) -> f64 {
        let throttled =
            now < self.deadline && self.sampled.is_some_and(|last| now - last < SAMPLE_EVERY_S);
        if !self.adaptive || !now.is_finite() || (homes.is_empty() && child.is_none()) || throttled
        {
            return self.deadline;
        }
        self.sampled = Some(now);
        let sample = starting_owner_pid(homes, child, host)
            .and_then(|pid| cpu_seconds(pid, host).map(|cpu| (pid, now, cpu)));
        if let (Some((pid, _, cpu)), Some((owner, start, base))) = (sample, self.window) {
            if pid == owner {
                if now - start < PROGRESS_WINDOW_S {
                    return self.deadline;
                }
                if cpu - base >= MIN_CPU_PER_WINDOW_S {
                    self.deadline = self.cap.min(self.deadline.max(now + LEAD_S));
                }
            }
        }
        self.window = sample;
        self.deadline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sample(u32, f64);

    impl Observations for Sample {
        fn verified_gateway(&self, _: &Path) -> Option<u32> {
            Some(self.0)
        }
        fn cpu_times(&self, pid: u32) -> Option<(f64, f64)> {
            (pid == self.0).then_some((self.1, 0.0))
        }
    }

    #[test]
    fn due_sample_ignores_throttle_and_cap_holds() {
        let mut r = StartRunway::new(None, 15.0, 0.0).unwrap();
        let homes = [PathBuf::from("profile")];
        r.extend(0.0, &[], None, &Sample(3, 0.0));
        r.extend(0.0, &homes, Some(4), &Sample(3, 0.0));
        r.extend(14.9, &homes, Some(4), &Sample(3, 0.0));
        assert_eq!(r.extend(15.0, &homes, Some(4), &Sample(3, 0.1)), 35.0);
        for t in 2..=20 {
            let at = f64::from(t) * 15.0;
            r.extend(at, &homes, None, &Sample(3, at));
        }
        assert_eq!(r.deadline, MAX_ADAPTIVE_TIMEOUT);
    }

    #[test]
    fn hard_timeout_and_new_owner() {
        assert!(StartRunway::new(Some(f64::NAN), 1.0, 0.0).is_err());
        for explicit in [None, Some(20.0)] {
            let mut r = StartRunway::new(explicit, 20.0, 0.0).unwrap();
            r.extend(0.0, &[], Some(1), &Sample(1, 0.0));
            r.extend(15.0, &[], Some(2), &Sample(2, 5.0));
            assert_eq!(r.extend(30.0, &[], Some(2), &Sample(2, 5.0)), 20.0);
        }
    }
}
