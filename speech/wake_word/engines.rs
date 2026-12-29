use super::phrases::{wake_display_key, WakeRoutes};
pub fn looks_like_path(s: &str) -> bool {
    s.contains(std::path::MAIN_SEPARATOR)
        || [".onnx", ".tflite", ".ppn"]
            .iter()
            .any(|suffix| s.ends_with(suffix))
}
pub fn normalized_audio(frame: &[i16]) -> Vec<f32> {
    frame.iter().map(|n| *n as f32 / 32768.0).collect()
}
pub struct Confirmation {
    threshold: f64,
    needed: u8,
    streak: u8,
}
impl Confirmation {
    pub fn new(sensitivity: f64, frames: u8) -> Self {
        Self {
            threshold: if sensitivity.is_finite() {
                sensitivity.clamp(0.0, 1.0)
            } else {
                0.6
            },
            needed: frames.clamp(1, 10),
            streak: 0,
        }
    }
    pub fn process(&mut self, scores: &[f64]) -> bool {
        if scores.iter().any(|v| v.is_finite() && *v >= self.threshold) {
            self.streak += 1;
        } else {
            self.reset();
        }
        if self.streak >= self.needed {
            self.reset();
            true
        } else {
            false
        }
    }
    pub fn reset(&mut self) {
        self.streak = 0;
    }
}
pub fn keyword_match<'a>(routes: &'a WakeRoutes, display: &str) -> Option<(&'a str, &'a str)> {
    routes
        .routes
        .iter()
        .find(|(phrase, _)| wake_display_key(phrase) == display)
        .map(|(phrase, profile)| (phrase.as_str(), profile.as_str()))
}
pub fn porcupine_detected(index: i32) -> bool {
    index >= 0
}
