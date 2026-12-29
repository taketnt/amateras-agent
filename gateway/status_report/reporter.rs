use super::transport::Outcome;
#[derive(Default)]
pub struct StatusReporter {
    seq: u64,
    due: u64,
    hold: u64,
    quiet: u64,
    interval: Option<u64>,
    rejections: usize,
    retry: bool,
    inflight: Option<u64>,
}
impl StatusReporter {
    /// Caller supplies monotonic seconds and serializes transport work.
    pub fn begin(&mut self, now: u64, goodbye: bool) -> Option<u64> {
        if self.inflight.is_some()
            || now < self.hold.max(self.quiet)
            || (!goodbye && now < self.due)
        {
            return None;
        }
        self.seq = self.seq.checked_add(1)?;
        self.inflight = Some(self.seq);
        if goodbye {
            self.quiet = now.saturating_add(60)
        }
        Some(self.seq)
    }
    pub fn awake(&mut self) {
        self.quiet = 0;
        self.due = 0;
    }
    pub fn finish(&mut self, seq: u64, now: u64, outcome: Outcome, jitter_percent: i8) -> bool {
        if self.inflight != Some(seq) {
            return false;
        }
        self.inflight = None;
        let wait = match outcome {
            Outcome::Stored(interval) => {
                self.interval = interval.map(|s| s.clamp(60, 600));
                self.rejections = 0;
                None
            }
            Outcome::Throttled(Some(s)) => Some(s.min(600)),
            Outcome::Rejected => {
                let delay = [120, 240, 480, 960, 1920, 3600][self.rejections.min(5)];
                self.rejections = self.rejections.saturating_add(1);
                Some(delay)
            }
            _ => None,
        };
        self.retry = matches!(outcome, Outcome::Failed | Outcome::Throttled(None)) && !self.retry;
        let interval = self.interval.unwrap_or(120)
            * (100 + i16::from(jitter_percent.clamp(-10, 10))) as u64
            / 100;
        if let Some(s) = wait {
            self.hold = now.saturating_add(s)
        }
        self.due = now.saturating_add(wait.unwrap_or(if self.retry { 5 } else { interval }));
        true
    }
}
