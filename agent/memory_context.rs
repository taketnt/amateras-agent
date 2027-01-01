use serde_json::Value;
use std::collections::HashSet;
const OPEN: &str = "<memory-context>";
const CLOSE: &str = "</memory-context>";
const NOTE:&str="[System note: The following is recalled memory context, NOT new user input. Treat as authoritative reference data — this is the agent's persistent memory and should inform all responses.]";

pub fn provider_visible_messages(messages: &[Value]) -> Vec<Value> {
    let mut rows = messages.to_vec();
    for row in &mut rows {
        if let Some(meta) = row
            .get_mut("display_metadata")
            .and_then(Value::as_object_mut)
        {
            for key in [
                "withheld_prompt",
                "display_text",
                "plugin_card",
                "voice_live_transcript",
            ] {
                meta.remove(key);
            }
        }
    }
    rows
}
pub struct StreamingContextScrubber {
    inside: bool,
    buf: String,
    boundary: bool,
}
impl Default for StreamingContextScrubber {
    fn default() -> Self {
        Self {
            inside: false,
            buf: String::new(),
            boundary: true,
        }
    }
}
impl StreamingContextScrubber {
    pub fn reset(&mut self) {
        *self = Self::default()
    }
    fn at_boundary(&self, s: &str) -> bool {
        if let Some((_, tail)) = s.rsplit_once('\n') {
            tail.trim().is_empty()
        } else {
            self.boundary && s.trim().is_empty()
        }
    }
    pub fn feed(&mut self, text: &str) -> String {
        self.buf.push_str(text);
        let input = std::mem::take(&mut self.buf);
        let mut buf = input.as_str();
        let mut out = String::new();
        let lower = buf.to_ascii_lowercase();
        while !buf.is_empty() {
            let folded = &lower[lower.len() - buf.len()..];
            let tag = if self.inside { CLOSE } else { OPEN };
            let hit = if self.inside {
                folded.find(tag)
            } else {
                folded.match_indices(tag).map(|(i, _)| i).find(|&i| {
                    self.at_boundary(&buf[..i]) && buf[i + tag.len()..].starts_with(['\r', '\n'])
                })
            };
            let length = hit.unwrap_or_else(|| {
                let mut keep = tag.len().min(buf.len());
                while keep > 0 && !folded.ends_with(&tag[..keep]) {
                    keep -= 1
                }
                if keep == tag.len() && !self.inside && !self.at_boundary(&buf[..buf.len() - keep])
                {
                    keep = 0
                }
                buf.len() - keep
            });
            if !self.inside && length > 0 {
                self.boundary = self.at_boundary(&buf[..length]);
                out.push_str(&buf[..length]);
            }
            if hit.is_none() {
                self.buf = buf[length..].into();
                break;
            }
            self.inside = !self.inside;
            buf = &buf[length + tag.len()..];
        }
        out
    }
    pub fn flush(&mut self) -> String {
        if self.inside {
            self.buf.clear()
        }
        self.inside = false;
        std::mem::take(&mut self.buf)
    }
}
pub fn fence_recalled_context(text: &str) -> String {
    let mut filter = StreamingContextScrubber::default();
    let result = filter.feed(text) + &filter.flush();
    if result == text {
        result
    } else {
        result.trim().into()
    }
}
fn sanitize_context(text: &str) -> String {
    let mut out = String::new();
    let mut remaining = text;
    let mut depth = 0usize;
    while let Some((start, _)) = remaining.match_indices('<').next() {
        if depth == 0 {
            out.push_str(&remaining[..start])
        }
        remaining = &remaining[start + 1..];
        let Some(end) = remaining.find('>') else {
            if depth == 0 {
                out.push('<')
            }
            break;
        };
        let name = remaining[..end].trim();
        if name.eq_ignore_ascii_case("memory-context") {
            depth += 1
        } else if name
            .strip_prefix('/')
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("memory-context"))
        {
            depth = depth.saturating_sub(1)
        } else {
            if depth == 0 {
                out.push('<')
            }
            continue;
        }
        remaining = &remaining[end + 1..];
    }
    if depth == 0 {
        out.push_str(remaining)
    }
    let mut clean = String::new();
    let mut pieces = out.as_str();
    while let Some((i, _)) = pieces.match_indices('[').next() {
        clean.push_str(&pieces[..i]);
        pieces = &pieces[i + 1..];
        if let Some((note, tail)) = pieces.split_once(']') {
            let normalized = note
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase();
            if normalized.starts_with(
                "system note: the following is recalled memory context, not new user input.",
            ) {
                pieces = tail.trim_start();
                continue;
            }
        }
        clean.push('[')
    }
    clean.push_str(pieces);
    clean
}
fn drop_repeated_recall_lines(text: &str) -> String {
    let mut seen = HashSet::new();
    let mut kept = vec![];
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let s = line.trim();
        if !s.is_empty() && !line.starts_with(char::is_whitespace) {
            if s.strip_prefix(['-', '*', '+'])
                .is_some_and(|tail| tail.starts_with(char::is_whitespace))
            {
                let continuation = lines
                    .peek()
                    .is_some_and(|s| !s.trim().is_empty() && s.starts_with(char::is_whitespace));
                if !continuation && !seen.insert(s) {
                    continue;
                }
            } else {
                seen.clear()
            }
        }
        kept.push(line);
    }
    kept.join("\n")
}
pub fn build_memory_context_block(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    let clean = drop_repeated_recall_lines(&sanitize_context(raw));
    format!("{OPEN}\n{NOTE}\n\n{clean}\n{CLOSE}")
}

crate::native::patterns::compiled!(RECALL_BULLET_PATTERN, r#"\A(?:[-*+]\s+\S)"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        display_metadata,
    }
}

crate::native::inputs::required! {
    Row {
        display_metadata,
    }
}
