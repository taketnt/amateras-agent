use super::{plugins::Plugins, providers::TTS_RESPONSE_BODY_LIMIT_BYTES};
use serde_json::Value;
pub const SPEECH_INTERRUPTED_NOTE: &str =
    "[Note: the user interrupted your previous spoken reply before it finished.]";
#[derive(Default)]
pub struct Interrupt(Option<std::time::Instant>);
impl Interrupt {
    pub fn mark_speech_interrupted(&mut self) {
        self.0 = Some(std::time::Instant::now());
    }
    pub fn take_speech_interrupted(&mut self) -> bool {
        self.0.take().is_some_and(|at| at.elapsed().as_secs() < 120)
    }
}
pub(super) fn spoken_prefix(s: &str) -> (String, Option<usize>) {
    let lower = s.to_ascii_lowercase();
    let mut start = 0;
    let mut scan = 0;
    let mut out = String::new();
    while let Some(i) = lower[scan..].find('<') {
        let i = scan + i;
        scan = i + 1;
        let tag = lower[scan..]
            .split(|c: char| c == '>' || c.is_whitespace())
            .next()
            .unwrap_or("");
        if !matches!(
            tag,
            "think"
                | "thinking"
                | "reasoning"
                | "thought"
                | "reasoning_scratchpad"
                | "思考"
                | "反思"
                | "推理"
                | "推敲"
                | "mm:think"
        ) {
            continue;
        }
        out.push_str(&s[start..i]);
        let end = format!("</{tag}>");
        let Some(n) = lower[scan..].find(&end) else {
            return (out, Some(i));
        };
        start = scan + n + end.len();
        scan = start;
    }
    out.push_str(&s[start..]);
    (out, None)
}
pub struct SentenceChunker {
    pub min_len: usize,
    buf: String,
}
impl Default for SentenceChunker {
    fn default() -> Self {
        Self::new(20)
    }
}
impl SentenceChunker {
    pub fn new(min_len: usize) -> Self {
        Self {
            min_len: min_len.max(1),
            buf: String::new(),
        }
    }
    pub fn from_config(cfg: &Value) -> Self {
        let v = &cfg["streaming"]["min_len"];
        let n = v
            .as_i64()
            .or_else(|| v.as_str()?.parse().ok())
            .unwrap_or(20);
        Self::new(n.max(1) as usize)
    }
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        self.buf.push_str(delta);
        let (clean, open) = spoken_prefix(&self.buf);
        if let Some(i) = open {
            self.buf = clean + &self.buf[i..];
            return vec![];
        }
        let mut out = vec![];
        let mut start = 0;
        let mut prev = ' ';
        let mut visible = 0;
        let mut length = 0;
        for (i, c) in clean.char_indices() {
            if length != 0 || !c.is_whitespace() {
                length += 1;
            }
            if !c.is_whitespace() {
                visible = length;
            }
            if (matches!(prev, '.' | '!' | '?') && c.is_whitespace()) || (c == '\n' && prev == '\n')
            {
                if visible >= self.min_len {
                    let end = i + c.len_utf8();
                    out.push(clean[start..end].to_owned());
                    start = end;
                    visible = 0;
                    length = 0;
                }
                prev = ' ';
            } else {
                prev = c;
            }
        }
        self.buf = clean[start..].into();
        out
    }
    pub fn flush(&mut self) -> Vec<String> {
        let (clean, _) = spoken_prefix(&std::mem::take(&mut self.buf));
        let tail = clean.trim();
        if tail.is_empty() {
            vec![]
        } else {
            vec![tail.into()]
        }
    }
}
impl crate::gateway::streaming_tts_consumer::ClauseSource for SentenceChunker {
    fn feed(&mut self, delta: Option<&str>) -> Vec<String> {
        match delta {
            Some(s) => self.push(s),
            None => self.flush(),
        }
    }
}
pub fn capped<I: IntoIterator<Item = Vec<u8>>>(chunks: I) -> impl Iterator<Item = Vec<u8>> {
    let mut remaining = TTS_RESPONSE_BODY_LIMIT_BYTES;
    chunks.into_iter().take_while(move |c| {
        if c.len() > remaining {
            false
        } else {
            remaining -= c.len();
            true
        }
    })
}
pub fn sample_rate_from_headers(headers: &Value) -> Option<u32> {
    let map = headers.as_object()?;
    let get = |name: &str| {
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    };
    if let Some(raw) = get("x-audio-sample-rate") {
        return raw
            .as_str()
            .map(str::trim)
            .map(str::to_string)
            .unwrap_or_else(|| raw.to_string())
            .parse::<u32>()
            .ok()
            .filter(|v| *v > 0);
    }
    let s = get("content-type")?.as_str()?.to_ascii_lowercase();
    for (i, _) in s.match_indices("rate") {
        if i != 0 && !s[..i].ends_with(';') && !s[..i].ends_with(char::is_whitespace) {
            continue;
        }
        if let Some(raw) = s[i + 4..].trim_start().strip_prefix('=') {
            return raw
                .trim_start()
                .split(|c: char| !c.is_ascii_digit())
                .next()?
                .parse::<u32>()
                .ok()
                .filter(|v| *v > 0);
        }
    }
    None
}
pub fn resolve_streaming_provider(
    cfg: &Value,
    preferred: Option<&str>,
    plugins: &Plugins<'_>,
    allowed: impl Fn(&str) -> bool,
) -> Option<(String, u32)> {
    let key = cfg["streaming"]["provider"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .or(preferred)
        .or_else(|| cfg["provider"].as_str())?
        .trim()
        .to_ascii_lowercase();
    if key == "auto" || !allowed(&key) {
        return None;
    }
    let rate = match key.as_str() {
        "openai" => {
            let raw = &cfg["openai"]["pcm_sample_rate"];
            raw.as_str()
                .map(str::trim)
                .map(str::to_string)
                .unwrap_or_else(|| raw.to_string())
                .parse::<u32>()
                .ok()
                .filter(|v| *v > 0)
                .unwrap_or(24000)
        }
        "elevenlabs" => 24000,
        _ => plugins.pcm_streaming_provider(&key, cfg)?.1,
    };
    Some((key, rate))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_reasoning() {
        let mut c = SentenceChunker::new(1);
        assert!(c.push("<thi").is_empty());
        assert!(c.push("nk>secret. ").is_empty());
        assert_eq!(c.push("</think>OK! "), ["OK! "]);
        c.push("tail<思考>secret");
        assert_eq!(c.flush(), ["tail"]);
    }
}
