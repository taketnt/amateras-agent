use super::{
    delivery::wrap_pcm_as_wav,
    streaming::{capped, SentenceChunker},
    text_normalize::prepare_spoken_text,
};
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
};
fn payload(v: &Value) -> Value {
    v.as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| v.clone())
}
pub fn first_written_artifact(raw: &Value, requested: &str) -> String {
    let v = payload(raw);
    let paths = v["file_paths"]
        .as_array()
        .filter(|a| !a.is_empty())
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&v["file_path"]));
    paths
        .iter()
        .filter_map(Value::as_str)
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0))
        .unwrap_or(requested)
        .into()
}
pub fn tool_error(raw: &Value) -> Option<String> {
    let v = payload(raw);
    (v["success"] == false).then(|| {
        v["error"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("speech synthesis failed")
            .to_owned()
    })
}
#[derive(Default)]
pub struct FailureNotice(AtomicBool);
impl FailureNotice {
    pub fn notify(&self, error: &str, callback: impl FnOnce(&str)) {
        if !self.0.swap(true, Ordering::AcqRel) {
            callback(error);
        }
    }
}
#[derive(Default)]
pub struct Int16Aligner(Option<u8>);
impl Int16Aligner {
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut data = Vec::with_capacity(chunk.len() + 1);
        if let Some(v) = self.0.take() {
            data.push(v);
        }
        data.extend_from_slice(chunk);
        if data.len() % 2 == 1 {
            self.0 = data.pop();
        }
        data
    }
    pub fn finish(&mut self, pad: bool) -> Option<[u8; 2]> {
        self.0.take().filter(|_| pad).map(|v| [v, 0])
    }
}
pub trait Output {
    fn pcm(&mut self, samples: &[u8], sample_rate: u32) -> Result<(), &'static str>;
    fn recover(&mut self) -> bool;
    fn wav(&mut self, wav: &[u8]) -> Result<(), &'static str>;
}
pub fn play_sentence(
    chunks: impl IntoIterator<Item = Vec<u8>>,
    rate: u32,
    stop: &AtomicBool,
    output: &mut impl Output,
) -> Result<(), &'static str> {
    if rate == 0 {
        return Err("invalid sample rate");
    }
    let mut align = Int16Aligner::default();
    let mut fallback = None::<Vec<u8>>;
    let mut emit = |bytes: &[u8]| {
        if bytes.is_empty() {
            return;
        }
        if let Some(buf) = &mut fallback {
            buf.extend_from_slice(bytes);
        } else if output.pcm(bytes, rate).is_err()
            && (!output.recover() || output.pcm(bytes, rate).is_err())
        {
            fallback = Some(bytes.into());
        }
    };
    for c in capped(chunks) {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        emit(&align.feed(&c));
    }
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    if let Some(pair) = align.finish(true) {
        emit(&pair);
    }
    if let Some(buf) = fallback {
        output.wav(&wrap_pcm_as_wav(&buf, rate, 1, 2)?)?;
    }
    Ok(())
}
#[derive(Default)]
pub struct SentencePipeline {
    chunker: SentenceChunker,
    queue: VecDeque<String>,
    finished: bool,
}
impl SentencePipeline {
    pub fn feed(&mut self, delta: Option<&str>) -> Result<(), &'static str> {
        if self.finished {
            return Err("closed speech stream");
        }
        let sentences = match delta {
            Some(s) => self.chunker.push(s),
            None => {
                self.finished = true;
                self.chunker.flush()
            }
        };
        for s in sentences {
            let text = prepare_spoken_text(&s, None);
            if self.queue.len() >= 256 {
                self.cancel();
                return Err("speech queue full");
            }
            if !text.is_empty() {
                self.queue.push_back(text);
            }
        }
        Ok(())
    }
    pub fn take_sentence(&mut self) -> Option<String> {
        self.queue.pop_front()
    }
    pub fn cancel(&mut self) {
        self.finished = true;
        self.queue.clear();
        self.chunker = SentenceChunker::default();
    }
}
