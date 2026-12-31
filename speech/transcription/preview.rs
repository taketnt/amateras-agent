use super::streaming::{streaming_stt_mode, INPUT_RATE};
use crate::utils::booleans::parse_bool;
use serde_json::Value;
use std::time::{Duration, Instant};
const BYTES_PER_S: usize = INPUT_RATE * 2;
const WINDOW: usize = BYTES_PER_S / 10;
pub const PREVIEW_ONLY: &str = "live preview only: transcribe the recorded clip";
pub fn has_speech(pcm: &[u8]) -> bool {
    pcm.chunks_exact(WINDOW).any(|chunk| {
        chunk
            .chunks_exact(2)
            .map(|s| {
                let v = i64::from(i16::from_le_bytes([s[0], s[1]]));
                v * v
            })
            .sum::<i64>()
            >= 500 * 500 * (WINDOW / 2) as i64
    })
}
pub fn shown_text(transcript: &str) -> &str {
    let mut s = transcript.trim();
    while let Some((base, last)) = s.rsplit_once(char::is_whitespace) {
        if last.chars().any(|c| c.is_alphanumeric() || c == '_') {
            break;
        }
        s = base.trim_end();
    }
    s
}
pub fn preview_available(
    stt: &Value,
    voice: &Value,
    purpose: &str,
    provider: &str,
    has_stream: bool,
    approved: bool,
) -> bool {
    if !approved
        || !parse_bool(&stt["enabled"], true)
        || has_stream
        || matches!(provider, "" | "none")
    {
        return false;
    }
    let mode = streaming_stt_mode(voice);
    if matches!(provider, "local" | "local_command") {
        mode != "off"
    } else {
        mode == "on" || purpose == "dictation" && parse_bool(&stt["streaming"], false)
    }
}
pub struct RetranscribeSession {
    heard: Vec<u8>,
    checked: usize,
    sent: usize,
    spoke: bool,
    over: bool,
    due: Instant,
    pub runs: usize,
    pub audio_s: f64,
    pub spoken_s: f64,
}
impl RetranscribeSession {
    pub fn new(now: Instant) -> Self {
        Self {
            heard: Vec::new(),
            checked: 0,
            sent: 0,
            spoke: false,
            over: false,
            due: now + Duration::from_millis(700),
            runs: 0,
            audio_s: 0.,
            spoken_s: 0.,
        }
    }
    pub fn cancel(&mut self) {
        self.heard.clear();
        self.over = true
    }
    /// Yield a snapshot for an explicitly authorized host, never start an inference.
    pub fn feed(&mut self, pcm: &[u8], now: Instant, allowed: bool, ended: bool) -> Option<&[u8]> {
        self.spoken_s += pcm.len() as f64 / BYTES_PER_S as f64;
        if self.over || ended || !allowed || pcm.len() > 30 * BYTES_PER_S - self.heard.len() {
            self.cancel();
            return None;
        }
        self.heard.extend_from_slice(pcm);
        let len = self.heard.len();
        if !self.spoke && len - self.checked >= WINDOW {
            self.spoke = has_speech(&self.heard[self.checked..]);
            self.checked = len - len % WINDOW;
        }
        if !self.spoke || len <= self.sent || len < 6 * WINDOW || now < self.due {
            return None;
        }
        self.sent = len;
        self.runs += 1;
        self.audio_s += len as f64 / BYTES_PER_S as f64;
        self.due = now + Duration::from_millis(700);
        Some(&self.heard)
    }
}
#[test]
fn preview_bounds() {
    let pcm = 500i16.to_le_bytes().repeat(WINDOW * 3);
    assert!(!has_speech(&pcm[..WINDOW - 1]));
    assert!(has_speech(&pcm));
    assert_eq!(shown_text("こんにちは。 ! ? "), "こんにちは。");
    let now = Instant::now();
    let mut s = RetranscribeSession::new(now);
    assert!(s.feed(&pcm, now, true, false).is_none());
    assert!(s
        .feed(&[], now + Duration::from_secs(1), false, false)
        .is_none());
    assert!(s
        .feed(&pcm, now + Duration::from_secs(2), true, false)
        .is_none());
}

crate::native::patterns::compiled!(TRAILING_NOISE_PATTERN, r#"(?:\s+[^\w\s]+)+\s*$"#);
