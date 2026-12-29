use super::{engines::Confirmation, phrases::wake_on};
use serde_json::Value;
pub const SAMPLE_RATE: usize = 16000;
pub fn provider(cfg: &Value, supported: impl Fn(&str) -> bool) -> String {
    let p = cfg["provider"]
        .as_str()
        .unwrap_or("auto")
        .trim()
        .to_ascii_lowercase();
    if !p.is_empty() && p != "auto" {
        return p;
    }
    ["openwakeword", "sherpa", "porcupine"]
        .into_iter()
        .find(|s| supported(s))
        .unwrap_or("porcupine")
        .into()
}
pub fn resolve_capture_mode(
    cfg: &Value,
    prefer_client: bool,
    force_local: bool,
    device_ready: bool,
) -> &'static str {
    if force_local {
        return "local";
    }
    match cfg["capture"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "client" | "remote" | "external" => "client",
        s if s != "local" && prefer_client && !device_ready => "client",
        _ => "local",
    }
}
pub fn wake_surface_enabled(surface: &str, cfg: &Value) -> bool {
    let want = cfg["surface"].as_str().unwrap_or("auto").trim();
    wake_on(&cfg["enabled"])
        && (want.is_empty()
            || want.eq_ignore_ascii_case("auto")
            || want.eq_ignore_ascii_case(surface.trim()))
}
pub fn resample_audio_frame(frame: &[i16], length: usize) -> Vec<i16> {
    if length == 0 {
        return vec![];
    }
    if frame.is_empty() {
        return vec![0; length];
    }
    let n = frame.len();
    if n == length {
        return frame.to_vec();
    }
    (0..length)
        .map(|i| {
            let value = if n > length {
                let edge = |k: usize| ((k as u128 * n as u128) / length as u128) as usize;
                let slice = &frame[edge(i)..edge(i + 1)];
                slice.iter().map(|v| *v as f64).sum::<f64>() / slice.len() as f64
            } else {
                let x = i as f64 * (n - 1) as f64 / (length - 1) as f64;
                let left = x.floor() as usize;
                let right = (left + 1).min(n - 1);
                frame[left] as f64 * (1.0 - x.fract()) + frame[right] as f64 * x.fract()
            };
            value.round_ties_even() as i16
        })
        .collect()
}
pub struct Detector {
    confirm: Confirmation,
    last: Option<f64>,
    busy: bool,
    paused: bool,
    quiet: usize,
}
impl Detector {
    pub fn new(cfg: &Value) -> Self {
        let s = &cfg["sensitivity"];
        let f = &cfg["confirmation_frames"];
        let sensitivity = s
            .as_f64()
            .or_else(|| s.as_str()?.parse().ok())
            .unwrap_or(0.6);
        let count = f
            .as_i64()
            .or_else(|| f.as_str()?.parse().ok())
            .unwrap_or(3)
            .clamp(1, 10);
        Self {
            confirm: Confirmation::new(sensitivity, count as u8),
            last: None,
            busy: false,
            paused: false,
            quiet: 0,
        }
    }
    pub fn pause(&mut self) {
        self.paused = true;
        self.confirm.reset();
    }
    pub fn resume(&mut self) {
        self.paused = false;
    }
    pub fn complete(&mut self) {
        self.busy = false;
    }
    pub fn note_silence(&mut self, local: &[i16]) -> bool {
        if local.iter().all(|v| v.unsigned_abs() <= 10) {
            self.quiet = self.quiet.saturating_add(local.len());
        } else {
            self.quiet = 0;
        }
        self.quiet >= SAMPLE_RATE * 10
    }
    pub fn feed(&mut self, scores: &[f64], now: f64) -> bool {
        if self.paused
            || !now.is_finite()
            || !self.confirm.process(scores)
            || self.last.is_some_and(|t| now - t < 2.0)
        {
            return false;
        }
        self.last = Some(now);
        !std::mem::replace(&mut self.busy, true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silence_and_confirmation() {
        assert_eq!(resample_audio_frame(&[0, 1, 2, 3], 2), vec![0, 2]);
        assert_eq!(resample_audio_frame(&[0, 2], 3), vec![0, 1, 2]);
        let mut detector = Detector::new(&Value::Null);
        assert!(!detector.feed(&[0.9], 1.0));
        assert!(!detector.feed(&[0.9], 1.1));
        assert!(detector.feed(&[0.9], 1.2));
        detector.complete();
        for _ in 0..3 {
            assert!(!detector.feed(&[0.9], 2.0));
        }
    }
}
