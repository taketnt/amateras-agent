//! PCM16 stream adaptation. No socket or microphone access.
use crate::utils::booleans::parse_bool;
use serde_json::Value;
pub const INPUT_RATE: usize = 16000;

pub fn streaming_stt_mode(voice: &Value) -> &'static str {
    match &voice["streaming_stt"] {
        Value::Bool(true) => "on",
        Value::Bool(false) => "off",
        Value::String(s) if s.trim().eq_ignore_ascii_case("on") => "on",
        Value::String(s) if s.trim().eq_ignore_ascii_case("off") => "off",
        _ => "auto",
    }
}
pub fn streaming_enabled(stt: &Value, purpose: &str, voice: &Value) -> bool {
    let mode = streaming_stt_mode(voice);
    if purpose == "conversation" {
        mode != "off"
    } else {
        mode == "on" || parse_bool(&stt["streaming"], false)
    }
}
pub struct Resampler {
    src: usize,
    dst: usize,
    carry: Vec<i16>,
    pos: f64,
}
impl Resampler {
    pub fn new(src: usize, dst: usize) -> Result<Self, &'static str> {
        if src == 0 || dst == 0 || dst > src.saturating_mul(1024) {
            return Err("Invalid resampling ratio");
        }
        Ok(Self {
            src,
            dst,
            carry: vec![],
            pos: 0.,
        })
    }
    pub fn process(&mut self, pcm: &[u8]) -> Vec<u8> {
        if self.src == self.dst || pcm.is_empty() {
            return pcm.to_vec();
        }
        self.carry.extend(
            pcm.chunks_exact(2)
                .map(|s| i16::from_le_bytes([s[0], s[1]])),
        );
        let mut out = Vec::new();
        if self.src % self.dst == 0 {
            let step = self.src / self.dst;
            for chunk in self.carry.chunks_exact(step) {
                let sum: i64 = chunk.iter().map(|&s| i64::from(s)).sum();
                out.extend((sum.div_euclid(step as i64) as i16).to_le_bytes());
            }
            self.carry.drain(..self.carry.len() / step * step);
        } else {
            let ratio = self.src as f64 / self.dst as f64;
            while self.pos < (self.carry.len().saturating_sub(1) as f64) {
                let i = self.pos as usize;
                let a = self.carry[i] as f64;
                let b = self.carry[i + 1] as f64;
                out.extend(((a + (b - a) * self.pos.fract()) as i16).to_le_bytes());
                self.pos += ratio;
            }
            let keep = self.pos as usize;
            self.carry.drain(..keep.min(self.carry.len()));
            self.pos -= keep as f64;
        }
        out
    }
}
pub struct StreamingSession {
    converter: Resampler,
    partial: String,
    ended: bool,
    cancelled: bool,
}
impl StreamingSession {
    pub fn start(rate: usize, approved: bool) -> Result<Self, &'static str> {
        if !approved {
            return Err("Streaming not authorized");
        }
        Ok(Self {
            converter: Resampler::new(rate, INPUT_RATE)?,
            partial: String::new(),
            ended: false,
            cancelled: false,
        })
    }
    pub fn push(&mut self, pcm: &[u8], approved: bool) -> Result<Vec<u8>, &'static str> {
        if !approved {
            self.cancel()
        }
        if self.ended {
            return Err("Stream closed");
        }
        Ok(self.converter.process(pcm))
    }
    pub fn set_partial(&mut self, s: &str) -> bool {
        if self.cancelled || self.partial == s {
            return false;
        }
        self.partial = s.into();
        true
    }
    pub fn partial(&self) -> &str {
        &self.partial
    }
    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.partial.clear();
        self.end_audio()
    }
    pub fn end_audio(&mut self) {
        self.ended = true;
        self.converter.carry.clear()
    }
    pub fn finalize(self, result: Value) -> Result<Value, &'static str> {
        if self.cancelled {
            Err("cancelled")
        } else if !self.ended {
            Err("Stream active")
        } else {
            Ok(result)
        }
    }
}
#[test]
fn carry_and_floor() {
    let mut r = Resampler::new(32000, 16000).unwrap();
    assert!(r.process(&(-3i16).to_le_bytes()).is_empty());
    assert_eq!(r.process(&[0, 0]), (-2i16).to_le_bytes().to_vec());
    let mut r = Resampler::new(8000, 16000).unwrap();
    assert!(r.process(&[0, 0]).is_empty());
    assert_eq!(r.process(&[4, 0]), vec![0, 0, 2, 0]);
}
