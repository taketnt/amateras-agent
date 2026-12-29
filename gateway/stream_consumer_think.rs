//! Stateful reasoning filter. Complete tags may be split across arbitrary UTF-8 deltas.
const TAGS: [&str; 10] = [
    "think",
    "thinking",
    "reasoning",
    "thought",
    "reasoning_scratchpad",
    "思考",
    "反思",
    "推理",
    "推敲",
    "mm:think",
];
pub struct StreamThinkFilter {
    partial: String,
    depth: usize,
    boundary: bool,
}
impl Default for StreamThinkFilter {
    fn default() -> Self {
        Self {
            partial: String::new(),
            depth: 0,
            boundary: true,
        }
    }
}
impl StreamThinkFilter {
    pub fn hidden(&self) -> bool {
        self.depth != 0
    }
    pub fn push(&mut self, text: &str) -> String {
        let mut buf = std::mem::take(&mut self.partial);
        buf.push_str(text);
        let mut out = String::new();
        let mut rest = buf.as_str();
        while !rest.is_empty() {
            let n = rest.find('<').unwrap_or(rest.len());
            if self.depth == 0 {
                let visible = &rest[..n];
                out.push_str(visible);
                if let Some((_, tail)) = visible.rsplit_once('\n') {
                    self.boundary = tail.trim().is_empty();
                } else if !visible.trim().is_empty() {
                    self.boundary = false;
                }
            }
            rest = &rest[n..];
            if rest.is_empty() {
                break;
            }
            let close = rest.starts_with("</");
            let start = if close { 2 } else { 1 };
            let tail = &rest[start..];
            let matched = TAGS.iter().find(|tag| {
                tail.get(..tag.len())
                    .is_some_and(|v| v.eq_ignore_ascii_case(tag))
                    && tail.as_bytes().get(tag.len()) == Some(&b'>')
            });
            if close || self.boundary || self.depth > 0 {
                if let Some(tag) = matched {
                    if close {
                        self.depth = self.depth.saturating_sub(1);
                    } else {
                        self.depth = self.depth.saturating_add(1);
                    }
                    rest = &tail[tag.len() + 1..];
                    continue;
                }
            }
            if TAGS.iter().any(|tag| {
                tag.get(..tail.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(tail))
            }) {
                self.partial.push_str(rest);
                break;
            }
            if self.depth == 0 {
                out.push('<');
                self.boundary = false;
            }
            rest = &rest[1..];
        }
        out
    }
    pub fn flush(&mut self) -> String {
        let tail = std::mem::take(&mut self.partial);
        if self.hidden() {
            String::new()
        } else {
            tail
        }
    }
}
pub fn filter(text: &str) -> String {
    let mut scrub = StreamThinkFilter::default();
    let mut out = scrub.push(text);
    out.push_str(&scrub.flush());
    out
}
