use std::time::Instant;
pub fn resolve_stream_max_lifetime(config: &serde_json::Value, stale_timeout: Option<f64>) -> f64 {
    let cap = config["agent"]["stream_max_lifetime"]
        .as_f64()
        .unwrap_or_default();
    if cap <= 0.0 || !cap.is_finite() {
        return 0.0;
    }
    stale_timeout
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .max(cap)
}
pub struct StreamLifetime {
    pub cap: f64,
    attempt: Option<u64>,
    started: Instant,
}
impl StreamLifetime {
    pub fn new(cap: f64) -> Self {
        Self {
            cap,
            attempt: None,
            started: Instant::now(),
        }
    }
    pub fn exceeded(&mut self, attempt: u64, now: Instant) -> Option<f64> {
        if self.cap <= 0.0 || !self.cap.is_finite() {
            return None;
        }
        if self.attempt != Some(attempt) {
            self.attempt = Some(attempt);
            self.started = now;
            return None;
        }
        let elapsed = now.saturating_duration_since(self.started).as_secs_f64();
        if elapsed <= self.cap {
            return None;
        }
        self.started = now;
        Some(elapsed)
    }
}
