//! Local PCM analysis only; no device access or recording is started.
use serde_json::Value;
use std::collections::VecDeque;
pub const SAMPLE_RATE: usize = 16000;
pub const SILENCE_RMS_THRESHOLD: f64 = 200.0;
pub const SILENCE_DURATION_SECONDS: f64 = 3.0;
pub fn rms(frame: &[i16]) -> f64 {
    if frame.is_empty() {
        return 0.0;
    }
    (frame.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / frame.len() as f64).sqrt()
}
pub fn device_selector(raw: &Value) -> Option<Value> {
    if raw.is_i64() || raw.is_u64() {
        return Some(raw.clone());
    }
    raw.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.into()))
}
pub fn beep_volume(cfg: &Value) -> f64 {
    let v = &cfg["beep_volume"];
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|v| (0.0..=1.0).contains(v))
        .unwrap_or(0.3)
}
pub struct BargeDetector {
    mult: f64,
    calibration: usize,
    window: usize,
    grace: usize,
    ambient: VecDeque<f64>,
    recent: VecDeque<bool>,
    floor: f64,
    locked: bool,
    last_playing: bool,
    remaining: usize,
    since: usize,
}
impl BargeDetector {
    pub fn new(mult: f64, calibration: usize, window: usize, grace: usize) -> Self {
        Self {
            mult,
            calibration,
            window: window.max(1),
            grace,
            ambient: VecDeque::new(),
            recent: VecDeque::new(),
            floor: SILENCE_RMS_THRESHOLD,
            locked: false,
            last_playing: false,
            remaining: 0,
            since: 10000,
        }
    }
    fn note(&mut self, v: f64) {
        if self.ambient.len() >= 100 {
            self.ambient.pop_front();
        }
        self.ambient.push_back(v);
        let mut a: Vec<_> = self.ambient.iter().copied().collect();
        a.sort_by(f64::total_cmp);
        let x = (a.len() - 1) as f64 * 0.9;
        let floor = a[x.floor() as usize] * (1.0 - x.fract()) + a[x.ceil() as usize] * x.fract();
        self.floor = floor.max(SILENCE_RMS_THRESHOLD);
    }
    pub fn feed(&mut self, rms: f64, playing: bool) -> Option<&'static str> {
        if !rms.is_finite() || rms < 0.0 {
            return None;
        }
        if !self.locked {
            if !playing {
                self.note(rms);
            }
            if !playing && self.ambient.len() < self.calibration {
                return None;
            }
            self.locked = true;
        }
        if playing && !self.last_playing && self.since > 33 {
            self.remaining = self.grace;
        }
        self.last_playing = playing;
        self.since = if playing {
            0
        } else {
            self.since.saturating_add(1)
        };
        let trigger = (self.floor * self.mult)
            .max(if playing { 1500.0 } else { 400.0 })
            .min(4000.0);
        if !playing && rms < trigger {
            self.note(rms);
        }
        let above = rms >= trigger && self.remaining == 0;
        self.remaining = self.remaining.saturating_sub(1);
        if self.recent.len() >= self.window {
            self.recent.pop_front();
        }
        self.recent.push_back(above);
        let needed = (self.window as f64 * 0.8).round_ties_even().max(1.0) as usize;
        (above && self.recent.iter().filter(|v| **v).count() >= needed).then_some(if playing {
            "playback"
        } else {
            "generation"
        })
    }
}
