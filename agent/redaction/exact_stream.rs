//! Scope-bound, immutable registry snapshot. Create a new stream after a registry change.
pub const VAULT_MASK: &str = "«redacted-vault-secret»";
pub const SOURCE_MASK: &str = "«redacted:secret-source»";
type Checked<T> = Result<T, &'static str>;
struct Pattern {
    key: String,
    mask: &'static str,
    failure: Vec<usize>,
}
impl Pattern {
    fn new(key: &str, mask: &'static str) -> Checked<Self> {
        if key.is_empty() || key.len() > 1_048_576 {
            return Err("invalid secret value");
        }
        let b = key.as_bytes();
        let mut failure = vec![0; b.len()];
        for i in 1..b.len() {
            let mut j = failure[i - 1];
            while j > 0 && b[i] != b[j] {
                j = failure[j - 1]
            }
            if b[i] == b[j] {
                j += 1
            }
            failure[i] = j;
        }
        Ok(Self {
            key: key.into(),
            mask,
            failure,
        })
    }
}
pub struct ExactValueStreamScrubber {
    patterns: Vec<Pattern>,
    pending: String,
    closed: bool,
}
impl ExactValueStreamScrubber {
    pub fn new(vault: &[String], sources: &[String]) -> Checked<Self> {
        let mut patterns = Vec::new();
        let mut total = 0usize;
        for (values, mask) in [(vault, VAULT_MASK), (sources, SOURCE_MASK)] {
            for value in values {
                total = total.saturating_add(value.len());
                if total > 8_388_608 || patterns.len() >= 65536 {
                    return Err("registry budget exceeded");
                }
                patterns.push(Pattern::new(value, mask)?);
            }
        }
        patterns.sort_by_key(|p| std::cmp::Reverse(p.key.chars().count()));
        Ok(Self {
            patterns,
            pending: String::new(),
            closed: false,
        })
    }
    fn scan(&self, text: &str, streaming: bool) -> Checked<(String, usize)> {
        if text.len() > 16_777_216 || text.len().saturating_mul(self.patterns.len()) > 256_000_000 {
            return Err("redaction scan budget exceeded");
        }
        let mut cut = text.len();
        let mut spans = Vec::new();
        for p in &self.patterns {
            let key = p.key.as_bytes();
            let mut j = 0;
            for (i, c) in text.bytes().enumerate() {
                while j > 0 && key[j] != c {
                    j = p.failure[j - 1]
                }
                if c == key[j] {
                    j += 1
                }
                if j == key.len() {
                    if spans.len() >= 262144 {
                        return Err("redaction match budget exceeded");
                    }
                    spans.push((i + 1 - j, i + 1, p.mask));
                    j = p.failure[j - 1];
                }
            }
            if streaming {
                cut = cut.min(text.len() - j)
            }
        }
        spans.sort_by_key(|s| (s.0, std::cmp::Reverse(s.1)));
        for &(start, end, _) in spans.iter().rev() {
            if start < cut && cut < end {
                cut = start
            }
        }
        let mut output = String::new();
        let mut cursor = 0;
        for (start, end, mask) in spans {
            if start >= cut {
                break;
            }
            if start >= cursor {
                output.push_str(&text[cursor..start]);
                output.push_str(mask);
            }
            cursor = cursor.max(end);
        }
        output.push_str(&text[cursor..cut]);
        if self.patterns.iter().any(|p| output.contains(&p.key)) {
            return Err("residual secret");
        }
        Ok((output, cut))
    }
    pub fn redact_exact_values(&self, text: &str) -> Checked<String> {
        Ok(self.scan(text, false)?.0)
    }
    pub fn held_back_bytes(&self) -> usize {
        self.pending.len()
    }
    pub fn feed(&mut self, text: &str) -> Checked<String> {
        if self.closed {
            return Err("redaction stream closed");
        }
        self.closed = true;
        if text.len() > 16_777_216 {
            return Err("redaction input too large");
        }
        self.pending.push_str(text);
        let (output, cut) = self.scan(&self.pending, true)?;
        self.pending.drain(..cut);
        self.closed = false;
        Ok(output)
    }
    pub fn flush(&mut self) -> Checked<String> {
        if self.closed {
            return Err("redaction stream closed");
        }
        self.closed = true;
        let pending = std::mem::take(&mut self.pending);
        let result = self.redact_exact_values(&pending)?;
        if !result
            .replace(VAULT_MASK, "")
            .replace(SOURCE_MASK, "")
            .is_empty()
        {
            return Err("incomplete secret prefix");
        }
        Ok(result)
    }
}
pub fn redact_exact_values(text: &str, vault: &[String], sources: &[String]) -> Checked<String> {
    ExactValueStreamScrubber::new(vault, sources)?.redact_exact_values(text)
}
#[test]
fn overlap_and_split() {
    let mut stream = ExactValueStreamScrubber::new(&["ab日".into()], &["日de".into()]).unwrap();
    assert_eq!(stream.feed("go ab").unwrap(), "go ");
    assert_eq!(stream.feed("日").unwrap(), "");
    assert_eq!(stream.feed("de!").unwrap(), format!("{VAULT_MASK}!"));
    assert_eq!(stream.flush().unwrap(), "");
    let mut split = ExactValueStreamScrubber::new(&["abcd".into()], &[]).unwrap();
    assert_eq!(split.feed("abc").unwrap(), "");
    assert!(split.flush().is_err());
}

pub const PREFIX_PROBE_CHARS: usize = 16;
pub const MAX_PROBE_MISSES: usize = 32;
