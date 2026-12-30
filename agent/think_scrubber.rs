//! Streaming and completed-message filtering. Byte offsets are always taken on UTF-8 boundaries.
pub const THINK_TAG_NAMES: &[&str] = &[
    "think",
    "thinking",
    "reasoning",
    "thought",
    "REASONING_SCRATCHPAD",
    "思考",
    "反思",
    "推理",
    "推敲",
    "mm:think",
];
pub const THINK_OPEN_TAGS: &[&str] = &[
    "<think>",
    "<thinking>",
    "<reasoning>",
    "<thought>",
    "<reasoning_scratchpad>",
    "<思考>",
    "<反思>",
    "<推理>",
    "<推敲>",
    "<mm:think>",
];
pub const THINK_CLOSE_TAGS: &[&str] = &[
    "</think>",
    "</thinking>",
    "</reasoning>",
    "</thought>",
    "</reasoning_scratchpad>",
    "</思考>",
    "</反思>",
    "</推理>",
    "</推敲>",
    "</mm:think>",
];

pub struct StreamingThinkScrubber {
    in_block: bool,
    buf: String,
    newline: bool,
    pub last_hidden: String,
}
impl Default for StreamingThinkScrubber {
    fn default() -> Self {
        Self {
            in_block: false,
            buf: String::new(),
            newline: true,
            last_hidden: String::new(),
        }
    }
}
fn boundary(prior: bool, s: &str) -> bool {
    s.rsplit_once('\n')
        .map_or(prior && s.trim().is_empty(), |(_, tail)| {
            tail.trim().is_empty()
        })
}
fn first_close(lower: &str) -> Option<(usize, usize)> {
    THINK_CLOSE_TAGS
        .iter()
        .filter_map(|tag| lower.find(*tag).map(|i| (i, tag.len())))
        .min()
}
fn orphan_free(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((i, n)) = first_close(&s.to_ascii_lowercase()) {
        out.push_str(&s[..i]);
        s = s[i + n..].trim_start_matches(&[' ', '\t', '\n', '\r'][..]);
    }
    out.push_str(s);
    out
}
impl StreamingThinkScrubber {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn reset(&mut self) {
        *self = Self::new();
    }
    fn emit(&mut self, out: &mut String, s: &str) {
        let visible = orphan_free(s);
        if !visible.is_empty() {
            self.newline = visible.ends_with('\n');
            out.push_str(&visible);
        }
    }
    pub fn feed(&mut self, text: &str) -> String {
        self.feed_inner(text, false)
    }
    // A preview cannot retract an inline span when its closing tag arrives
    // later. Prefer withholding a literal tag to publishing private text.
    pub(crate) fn preview(&mut self, text: &str) -> String {
        self.feed_inner(text, true)
    }
    fn feed_inner(&mut self, text: &str, strict: bool) -> String {
        self.last_hidden.clear();
        if text.is_empty() {
            return String::new();
        }
        let mut input = std::mem::take(&mut self.buf);
        input.push_str(text);
        let lower = input.to_ascii_lowercase();
        let mut out = String::new();
        let mut at = 0;
        while at < input.len() {
            let s = &input[at..];
            let low = &lower[at..];
            if self.in_block {
                if let Some((i, n)) = first_close(low) {
                    self.last_hidden.push_str(&s[..i]);
                    self.in_block = false;
                    at += i + n;
                    continue;
                }
            } else {
                let paired = THINK_OPEN_TAGS
                    .iter()
                    .zip(THINK_CLOSE_TAGS)
                    .filter_map(|(op, cl)| {
                        let i = low.find(*op)?;
                        let start = i + op.len();
                        let j = start + low[start..].find(*cl)?;
                        Some((i, start, j, j + cl.len()))
                    })
                    .min();
                let open = THINK_OPEN_TAGS
                    .iter()
                    .filter_map(|tag| {
                        low.match_indices(*tag)
                            .find(|(i, _)| strict || boundary(self.newline, &s[..*i]))
                            .map(|(i, _)| (i, tag.len()))
                    })
                    .min();
                if let Some((i, start, j, end)) = paired.filter(|p| open.is_none_or(|o| p.0 <= o.0))
                {
                    self.emit(&mut out, &s[..i]);
                    self.last_hidden.push_str(&s[start..j]);
                    at += end;
                    continue;
                }
                if let Some((i, n)) = open {
                    self.emit(&mut out, &s[..i]);
                    self.in_block = true;
                    at += i + n;
                    continue;
                }
            }
            let cut = low
                .rfind('<')
                .filter(|i| {
                    let suffix = &low[*i..];
                    THINK_CLOSE_TAGS
                        .iter()
                        .chain(THINK_OPEN_TAGS.iter().filter(|_| !self.in_block))
                        .any(|tag| tag.len() > suffix.len() && tag.starts_with(suffix))
                })
                .unwrap_or(s.len());
            self.buf = s[cut..].into();
            if self.in_block {
                self.last_hidden.push_str(&s[..cut]);
            } else {
                self.emit(&mut out, &s[..cut]);
            }
            break;
        }
        out
    }
    pub fn flush(&mut self) -> String {
        let tail = if self.in_block {
            String::new()
        } else {
            orphan_free(&self.buf)
        };
        self.buf.clear();
        self.in_block = false;
        self.newline = true;
        tail
    }
}

/// Full-buffer filtering also removes standalone XML tool calls.
pub fn strip_think_blocks(text: &str) -> String {
    let mut stream = StreamingThinkScrubber::new();
    let visible = stream.feed(text) + &stream.flush();
    let lower = visible.to_ascii_lowercase();
    let mut out = String::new();
    let mut at = 0;
    let tools = [
        "tool_call",
        "tool_calls",
        "tool_result",
        "function_call",
        "function_calls",
        "toolcall",
    ];
    while let Some(i) = lower[at..].find('<').map(|x| at + x) {
        out.push_str(&visible[at..i]);
        let Some(end) = lower[i..].find('>').map(|x| i + x + 1) else {
            at = i;
            break;
        };
        let tag = &lower[i + 1..end - 1];
        let closing = tag.starts_with('/');
        let full = tag
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or_default();
        let name = full.rsplit(':').next().unwrap_or_default();
        let trimmed = out.trim_end_matches(&[' ', '\t'][..]);
        let function = name == "function"
            && (trimmed.is_empty() || trimmed.ends_with(['\n', '\r', '.', '!', '?', ':']))
            && tag
                .split_whitespace()
                .any(|v| v == "name" || v.starts_with("name="));
        if tools.contains(&name) || function || (closing && name == "function") {
            if closing {
                at = visible.len() - visible[end..].trim_start().len();
                continue;
            }
            let closer = format!("</{full}>");
            if let Some(j) = lower[end..].find(&closer) {
                at = end + j + closer.len();
                continue;
            }
            if !function && boundary(true, &out) {
                return out;
            }
        }
        if THINK_OPEN_TAGS.contains(&&lower[i..end]) {
            at = visible.len() - visible[end..].trim_start().len();
        } else {
            out.push('<');
            at = i + 1;
        }
    }
    out.push_str(&visible[at..]);
    out
}
