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
#[derive(Debug)]
pub struct StreamLifetimeExceeded {
    pub elapsed: f64,
    pub cap: f64,
}
// General format with six significant digits. Choose the notation after
// rounding so a carry across a power of ten changes the exponent too.
fn format_cap(value: f64) -> String {
    let scientific = format!("{value:.5e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let exp: i32 = exponent.parse().expect("formatted decimal exponent");
    if !(-4..6).contains(&exp) {
        let digits = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{digits}e{exp:+03}");
    }
    let decimal = format!("{value:.precision$}", precision = (5 - exp) as usize);
    if decimal.contains('.') {
        decimal
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        decimal
    }
}
impl std::fmt::Display for StreamLifetimeExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f,"Response still streaming after {:.0}s, cut by agent.stream_max_lifetime ({}s). Raise agent.stream_max_lifetime, or set it to 0 to turn the cap off, if this model legitimately streams this long.",self.elapsed,format_cap(self.cap))
    }
}
impl std::error::Error for StreamLifetimeExceeded {}

pub(super) fn lifetime_exceeded(elapsed: f64, cap: f64) -> bool {
    cap.is_finite() && cap > 0. && elapsed > cap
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
        if !lifetime_exceeded(elapsed, self.cap) {
            return None;
        }
        self.started = now;
        Some(elapsed)
    }
}

#[cfg(test)]
mod stream_wait_tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;
    #[test]
    fn disabled_floor_and_restart() {
        for value in [
            json!(false),
            json!(true),
            json!(0),
            json!(-1),
            json!("12"),
            json!(null),
        ] {
            assert_eq!(
                resolve_stream_max_lifetime(
                    &json!({"agent":{"stream_max_lifetime":value}}),
                    Some(100.)
                ),
                0.
            );
        }
        let config = json!({"agent":{"stream_max_lifetime":10}});
        assert_eq!(
            resolve_stream_max_lifetime(&config, Some(f64::INFINITY)),
            10.
        );
        assert_eq!(resolve_stream_max_lifetime(&config, Some(20.)), 20.);
        let mut timer = StreamLifetime::new(10.);
        let start = Instant::now();
        for (attempt, t, expected) in [
            (1, 0, None),
            (1, 10, None),
            (1, 11, Some(11.)),
            (1, 12, None),
            (2, 30, None),
            (2, 41, Some(11.)),
        ] {
            assert_eq!(
                timer.exceeded(attempt, start + Duration::from_secs(t)),
                expected
            );
        }
        let message = StreamLifetimeExceeded {
            elapsed: 11.,
            cap: 10.,
        }
        .to_string();
        assert!(
            message.contains("11s")
                && message.contains("agent.stream_max_lifetime (10s)")
                && message.contains("set it to 0")
        );
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;
    #[test]
    fn cap_uses_six_significant_digits() {
        for (cap, formatted) in [
            (1234.5678, "1234.57"),
            (1e7, "1e+07"),
            (0.00001, "1e-05"),
            (0.0001, "0.0001"),
            (999999.9, "1e+06"),
            (900., "900"),
            (1.23, "1.23"),
        ] {
            let message = StreamLifetimeExceeded { elapsed: 5., cap }.to_string();
            assert!(message.contains(&format!("({formatted}s)")), "{message}");
        }
    }
}
