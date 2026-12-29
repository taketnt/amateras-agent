//! Resolve context and summary budgets from configuration and provider limits.
use serde_json::Value;

pub const FALLBACK_CONTEXT_LENGTH: usize = 256_000;
pub const DEFAULT_IMAGE_COST: usize = 1_500;
pub use super::_in_place::{in_place_compaction, IN_PLACE_DEPRECATION_WARNING};

fn boolean(v: &Value, default: bool) -> bool {
    if let Some(b) = v.as_bool() {
        return b;
    }
    match v
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => default,
    }
}

fn integer(v: &Value, default: usize, min: usize, max: usize) -> usize {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .or_else(|| {
            v.as_f64()
                .filter(|n| *n >= 0. && *n < usize::MAX as f64)
                .map(|n| n as usize)
        })
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| (min..=max).contains(n))
        .unwrap_or(default)
}

pub fn compute_threshold(effective: usize, ratio: f64) -> usize {
    if effective <= 1 {
        return 1;
    }
    let pct = (effective as f64 * ratio) as usize;
    let cap = (effective as f64 * 0.85) as usize;
    let floor = pct.max(64_000.min(cap));
    if floor >= effective {
        cap.clamp(1, effective - 1)
    } else {
        floor
    }
}

pub fn compute_tail_budget(context_length: usize, threshold: usize) -> usize {
    if context_length == 0 {
        return 10_000;
    }
    let window = (context_length / 40).min(25_000);
    if threshold == 0 {
        return window.max(10_000);
    }
    let half = threshold / 2;
    let term = if threshold <= 2_000 {
        window
    } else {
        window.min(half)
    };
    term.max(10_000.min(half))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactionPolicy {
    pub enabled: bool,
    pub context_length: usize,
    pub threshold: usize,
    pub tail_budget: usize,
    pub protect_first_n: usize,
    pub protect_last_n: usize,
    pub max_attempts: usize,
    pub abort_on_failure: bool,
    pub input_window: usize,
    pub image_cost: usize,
}

impl Default for CompactionPolicy {
    fn default() -> Self {
        Self::from_config(&Value::Null, None, None, DEFAULT_IMAGE_COST)
    }
}

impl CompactionPolicy {
    pub fn from_config(
        config: &Value,
        window: Option<usize>,
        stated: Option<usize>,
        image_cost: usize,
    ) -> Self {
        let section = &config["compression"];
        let configured = integer(&config["model"]["context_length"], 0, 1, usize::MAX);
        let context_length = [stated.unwrap_or(0), configured, window.unwrap_or(0)]
            .into_iter()
            .find(|n| *n > 0)
            .unwrap_or(FALLBACK_CONTEXT_LENGTH);
        let reserve = integer(&config["agent"]["max_tokens"], 0, 0, usize::MAX);
        let input_window = if reserve < context_length {
            context_length - reserve
        } else {
            context_length
        };
        let raw = &section["threshold"];
        let mut ratio = raw
            .as_f64()
            .or_else(|| raw.as_str()?.trim().parse().ok())
            .filter(|v| (0.01..=1.0).contains(v))
            .unwrap_or(0.5);
        if context_length < 512_000 {
            ratio = ratio.max(0.75);
        }
        let cap = integer(&section["threshold_tokens"], 0, 1, usize::MAX);
        let mut threshold = compute_threshold(input_window, ratio);
        if cap > 0 {
            threshold = threshold.min(cap).min(context_length);
        }
        Self {
            enabled: boolean(&section["enabled"], true),
            context_length,
            threshold,
            tail_budget: compute_tail_budget(context_length, threshold),
            protect_first_n: integer(&section["protect_first_n"], 3, 0, usize::MAX),
            protect_last_n: integer(&section["protect_last_n"], 20, 1, usize::MAX),
            max_attempts: integer(&section["max_attempts"], 3, 1, 10),
            abort_on_failure: boolean(&section["abort_on_summary_failure"], false),
            input_window,
            image_cost: image_cost.max(1),
        }
    }
    pub fn soft_ceiling(&self) -> usize {
        self.tail_budget
            .max((self.tail_budget.saturating_mul(3) / 2).min(self.context_length / 5))
    }
    pub fn max_summary_tokens(&self) -> usize {
        (self.context_length / 20).min(10_000)
    }
    pub fn summary_budget(&self, input_tokens: usize) -> usize {
        (input_tokens / 5).min(self.max_summary_tokens()).max(2_000)
    }
}

// Keep delimiters needed to distinguish a context statement from a quota.
fn tokens(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            continue;
        }
        if start < i {
            words.push(&text[start..i]);
        }
        let end = i + c.len_utf8();
        if !c.is_whitespace() || c == '\n' {
            words.push(&text[i..end]);
        }
        start = end;
    }
    if start < text.len() {
        words.push(&text[start..]);
    }
    words
}

fn has_quota(w: &[&str]) -> bool {
    w.iter().enumerate().any(|(i, &s)| match s {
        "tpm" => true,
        "output" => matches!(
            w.get(i + 1).copied(),
            Some("limit" | "limits" | "token" | "tokens")
        ),
        "token" | "tokens" => matches!(
            &w[i + 1..],
            ["per", "minute", ..] | ["/", "min" | "minute", ..]
        ),
        _ => false,
    })
}

fn context_phrase(mut w: &[&str]) -> bool {
    if matches!(
        w.last().copied(),
        Some("length" | "size" | "window" | "limit")
    ) {
        w = &w[..w.len() - 1];
    }
    w.ends_with(&["max", "context"]) || w.ends_with(&["maximum", "context"])
}

fn prompt_overflow(w: &[&str]) -> bool {
    if w.len() < 7
        || w[w.len() - 1] != ">"
        || !matches!(w[w.len() - 2], "token" | "tokens")
        || !w[w.len() - 3].bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let lead = &w[..w.len() - 3];
    lead.ends_with(&["prompt", "too", "long", ":"])
        || lead.ends_with(&["prompt", "is", "too", "long", ":"])
}

fn limit_rank(words: &[&str], i: usize, quota: bool) -> Option<usize> {
    let mut left = &words[..i];
    let right = &words[i + 1..];
    let next = right.first().copied().unwrap_or_default();
    let mut model = left;
    if matches!(model.last().copied(), Some(":" | "=" | "(")) {
        model = &model[..model.len() - 1];
    }
    model = model.strip_suffix(&["is"]).unwrap_or(model);
    if model.ends_with(&["max_model_len"]) {
        return Some(0);
    }
    if model.ends_with(&["maximum", "model", "length"]) {
        return Some(1);
    }
    if quota {
        if matches!(left.last().copied(), Some(":" | "=")) {
            left = &left[..left.len() - 1];
        }
        if matches!(left.last().copied(), Some("is" | "of")) {
            left = &left[..left.len() - 1];
        }
        if context_phrase(left) {
            return Some(2);
        }
        if left.ends_with(&["context", "limit"]) {
            return Some(3);
        }
        if let Some(before) = left.strip_suffix(&["context", "window"]) {
            let before = before.strip_suffix(&["model"]).unwrap_or(before);
            if before.is_empty()
                || matches!(before.last().copied(), Some("." | ":" | ";" | "," | "\n"))
            {
                return Some(4);
            }
        }
        if prompt_overflow(left) && matches!(next, "max" | "maximum") {
            let rest = &right[1..];
            let ended = |r: &[&str]| r.is_empty() || matches!(r[0], "." | ";" | "," | "\n");
            if let Some(tail) = rest.strip_prefix(&["context"]) {
                let tail = if matches!(
                    tail.first().copied(),
                    Some("length" | "size" | "window" | "limit")
                ) {
                    &tail[1..]
                } else {
                    tail
                };
                if ended(tail) {
                    return Some(5);
                }
            }
            if ended(rest) && !words[..i - 3].contains(&words[i]) && !rest.contains(&words[i]) {
                return Some(6);
            }
        }
        return None;
    }
    if matches!(left.last().copied(), Some("is" | "of" | ":")) {
        left = &left[..left.len() - 1];
    }
    let dimensional = matches!(left.last().copied(), Some("length" | "size" | "window"));
    if dimensional {
        left = &left[..left.len() - 1];
    }
    let contextual = left.ends_with(&["context"]);
    if contextual {
        left = &left[..left.len() - 1];
    }
    if matches!(left.last().copied(), Some("max" | "maximum" | "limit")) {
        return Some(2);
    }
    if dimensional && contextual {
        return Some(3);
    }
    if matches!(next, "context" | "limit") || matches!(right, ["token", "context" | "limit", ..]) {
        return Some(4);
    }
    if words[..i].ends_with(&[">"])
        && matches!(next, "maximum" | "max" | "limit" | "token" | "tokens")
    {
        return Some(5);
    }
    if matches!(next, "maximum" | "max") {
        return Some(6);
    }
    if let Some(start) = left.strip_suffix(&["up", "to"]) {
        let start = start.strip_suffix(&["only"]).unwrap_or(start);
        if matches!(start.last().copied(), Some("supports" | "support")) {
            return Some(7);
        }
    }
    None
}

/// Return a provider-stated context window. Quota and output limits must
/// never be mistaken for the available context.
pub fn stated_window(message: &str) -> Option<usize> {
    let lower = message.to_ascii_lowercase();
    let words = tokens(&lower);
    let quota = has_quota(&words);
    let mut found = [None; 8];
    for (i, token) in words.iter().enumerate() {
        if token.len() < 4 || !token.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Some(rank) = limit_rank(&words, i, quota) {
            if rank >= 2 && quota && token.len() > 8 {
                continue;
            }
            found[rank].get_or_insert_with(|| token.parse::<usize>().unwrap_or_default());
        }
    }
    found
        .into_iter()
        .flatten()
        .find(|n| (1024..=10_000_000).contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn overrides_and_safe_reservations() {
        let cfg = json!({"compression":{"enabled":"off","threshold":"0.3","protect_first_n":0,
            "max_attempts":12,"abort_on_summary_failure":"yes"},"model":{"context_length":"100000"},
            "agent":{"max_tokens":20000}});
        let p = CompactionPolicy::from_config(&cfg, Some(500000), None, 0);
        assert_eq!(
            (p.input_window, p.threshold, p.image_cost),
            (80000, 64000, 1)
        );
        assert_eq!((p.protect_first_n, p.max_attempts), (0, 3));
        assert!(!p.enabled && p.abort_on_failure);
        assert_eq!(
            CompactionPolicy::from_config(&cfg, None, Some(16000), 1).input_window,
            16000
        );
        assert_eq!(CompactionPolicy::default().summary_budget(100), 2000);
    }
    #[test]
    fn small_windows_and_absolute_thresholds() {
        assert_eq!(compute_threshold(10000, 0.75), 8500);
        assert_eq!(compute_threshold(10000, 0.9), 9000);
        assert_eq!(compute_threshold(10000, 1.), 8500);
        assert_eq!(compute_tail_budget(1000000, 1000), 25000);
        assert_eq!(compute_tail_budget(1000000, 3000), 1500);
    }
    #[test]
    fn distinguish_context_from_quota() {
        assert_eq!(
            stated_window("max_model_len (65536), TPM 10000"),
            Some(65536)
        );
        assert_eq!(
            stated_window("TPM limit 8000; maximum context length is 128000"),
            Some(128000)
        );
        assert_eq!(stated_window("Output tokens limit 8192"), None);
        assert_eq!(
            stated_window("prompt is too long: 12000 tokens > 8192 maximum; 8192 TPM"),
            None
        );
        assert_eq!(
            stated_window("prompt is too long: 12000 tokens > 8192 maximum; 5000 TPM"),
            Some(8192)
        );
        assert_eq!(stated_window("supports only up to 4096"), Some(4096));
        assert_eq!(stated_window("maximum context window: 999"), None);
    }
}
