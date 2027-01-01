//! Resolve context and summary budgets from configuration and provider limits.
use crate::agent::context_compressor::{
    MIN_SUMMARY_TOKENS, SMALL_CTX_THRESHOLD_PERCENT, SMALL_CTX_WINDOW_LIMIT, SUMMARY_TOKENS_CEILING,
};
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
        if context_length < SMALL_CTX_WINDOW_LIMIT {
            ratio = ratio.max(SMALL_CTX_THRESHOLD_PERCENT);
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
        (self.context_length / 20).min(SUMMARY_TOKENS_CEILING)
    }
    pub fn summary_budget(&self, input_tokens: usize) -> usize {
        (input_tokens / 5)
            .min(self.max_summary_tokens())
            .max(MIN_SUMMARY_TOKENS)
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn starts_word(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .is_some_and(|tail| !tail.starts_with(word))
}

fn ends_word(s: &str, suffix: &str) -> bool {
    s.strip_suffix(suffix)
        .is_some_and(|head| !head.ends_with(word))
}

fn has_quota(text: &str) -> bool {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    for (i, _) in flat.char_indices() {
        if flat[..i].ends_with(word) {
            continue;
        }
        let t = &flat[i..];
        if starts_word(t, "tpm") {
            return true;
        }
        if let Some(s) = t.strip_prefix("output ") {
            if ["limit", "limits", "token", "tokens"]
                .iter()
                .any(|p| starts_word(s, p))
            {
                return true;
            }
        }
        if let Some(s) = t.strip_prefix("tokens").or_else(|| t.strip_prefix("token")) {
            let s = s.trim_start();
            if starts_word(s, "per minute")
                || s.strip_prefix('/').is_some_and(|tail| {
                    starts_word(tail.trim_start(), "min")
                        || starts_word(tail.trim_start(), "minute")
                })
            {
                return true;
            }
        }
    }
    false
}

fn strip_one<'a>(s: &'a str, choices: &[&str]) -> &'a str {
    choices
        .iter()
        .find_map(|&suffix| s.strip_suffix(suffix))
        .unwrap_or(s)
        .trim_end()
}

fn quota_context(prefix: &str) -> Option<usize> {
    let prefix = strip_one(strip_one(prefix, &[":", "="]), &["is", "of"]);
    if !["context", "limit", "length", "window", "size"]
        .iter()
        .any(|&s| prefix.ends_with(s))
    {
        return None;
    }
    let mut last = prefix.split_whitespace().rev().take(4).collect::<Vec<_>>();
    last.reverse();
    let phrase = last.join(" ");
    let head = strip_one(&phrase, &[" length", " size", " window", " limit"]);
    if ends_word(head, "max context") || ends_word(head, "maximum context") {
        return Some(2);
    }
    if ends_word(&phrase, "context limit") {
        return Some(3);
    }
    let previous = prefix.strip_suffix("window")?;
    if !previous.ends_with(char::is_whitespace) {
        return None;
    }
    let previous = previous.trim_end().strip_suffix("context")?;
    let previous = if previous.ends_with(char::is_whitespace) {
        previous
            .trim_end()
            .strip_suffix("model")
            .unwrap_or(previous)
    } else {
        previous
    };
    let previous = previous.trim_end_matches(|c: char| c.is_whitespace() && c != '\n');
    (previous.is_empty() || previous.ends_with(['.', ':', ';', ',', '\n'])).then_some(4)
}

// Consume the prompt portion backwards to exclude the prompt's own token
// count from the cross-check against surrounding TPM or output figures.
fn prompt_head(prefix: &str) -> Option<&str> {
    let rest = prefix.strip_suffix('>')?.trim_end();
    let rest = rest
        .strip_suffix("tokens")
        .or_else(|| rest.strip_suffix("token"))?;
    if !rest.ends_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_end();
    let before = rest.trim_end_matches(|c: char| c.is_ascii_digit());
    if before.len() == rest.len() {
        return None;
    }
    let before = before.trim_end().strip_suffix(':')?.trim_end();
    let (before, phrase) = before.rsplit_once("prompt")?;
    if before.ends_with(word) || !phrase.starts_with(char::is_whitespace) {
        return None;
    }
    let phrase = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(phrase.as_str(), "too long" | "is too long").then_some(before)
}

fn quota_prompt(prefix: &str, digits: &str, suffix: &str) -> Option<usize> {
    if !suffix.starts_with(char::is_whitespace) {
        return None;
    }
    let head = prompt_head(prefix)?;
    let tail = suffix.trim_start();
    let rest = tail
        .strip_prefix("maximum")
        .or_else(|| tail.strip_prefix("max"))?;
    let end = rest.find(['.', ';', ',', '\n']).unwrap_or(rest.len());
    let phrase = rest[..end].split_whitespace().collect::<Vec<_>>().join(" ");
    if rest.starts_with(char::is_whitespace)
        && matches!(
            phrase.as_str(),
            "context" | "context length" | "context size" | "context window" | "context limit"
        )
    {
        return Some(5);
    }
    if !phrase.is_empty() {
        return None;
    }
    let repeated = |s: &str| s.split(|c| !word(c)).any(|v| v == digits);
    (!repeated(head) && !repeated(rest)).then_some(6)
}

fn limit_rank(prefix: &str, digits: &str, suffix: &str, quota: bool) -> Option<usize> {
    let left = prefix.trim_end();
    let model = strip_one(strip_one(left, &[":", "=", "("]), &["is"]);
    if model.ends_with("max_model_len") {
        return Some(0);
    }
    if model.ends_with("maximum model length") {
        return Some(1);
    }
    if quota {
        if digits.len() > 8 || suffix.starts_with(word) {
            return None;
        }
        return quota_context(left).or_else(|| quota_prompt(left, digits, suffix));
    }
    let lead = strip_one(left, &["is", "of", ":"]);
    let base = strip_one(lead, &["length", "size", "window"]);
    let before = strip_one(base, &["context"]);
    if ["max", "maximum", "limit"]
        .iter()
        .any(|&p| before.ends_with(p))
    {
        return Some(2);
    }
    if lead != base && base.ends_with("context") {
        return Some(3);
    }
    let right = suffix.trim_start();
    let tail = right.strip_prefix("token").unwrap_or(right).trim_start();
    if tail.starts_with("context") || tail.starts_with("limit") {
        return Some(4);
    }
    if left.ends_with('>')
        && ["max", "limit", "token"]
            .iter()
            .any(|&p| right.starts_with(p))
    {
        return Some(5);
    }
    if starts_word(right, "maximum") || starts_word(right, "max") {
        return Some(6);
    }
    if prefix.ends_with(char::is_whitespace) {
        let mut words = left.split_whitespace().rev();
        if words.next() == Some("to") && words.next() == Some("up") {
            let mut verb = words.next()?;
            if verb == "only" {
                verb = words.next()?;
            }
            if verb.ends_with("support") || verb.ends_with("supports") {
                return Some(7);
            }
        }
    }
    None
}

/// Prefer explicit model limits even when quota numbers appear first.
pub fn stated_window(message: &str) -> Option<usize> {
    let lower = message.to_lowercase();
    let quota = has_quota(&lower);
    let mut found = [None; 8];
    let mut offset = 0;
    while let Some(start) = lower[offset..].find(|c: char| c.is_ascii_digit()) {
        let i = offset + start;
        let tail = &lower[i..];
        let suffix = tail.trim_start_matches(|c: char| c.is_ascii_digit());
        offset = lower.len() - suffix.len();
        let digits = &lower[i..offset];
        if digits.len() < 4 {
            continue;
        }
        if let Some(rank) = limit_rank(&lower[..i], digits, suffix, quota) {
            found[rank].get_or_insert_with(|| digits.parse::<usize>().unwrap_or_default());
        }
    }
    found
        .into_iter()
        .flatten()
        .find(|n| (1024..=10_000_000).contains(n))
}

crate::hermes_cli::config::readers! {
    Cfg {
        compression,
        model,
        agent,
    }
    ModelCfg {
        context_length,
    }
    AgentCfg {
        max_tokens,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    CompactionPolicy {
        enabled,
        context_length,
        threshold,
        tail_budget,
        protect_first_n,
        protect_last_n,
        max_attempts,
        abort_on_failure,
        input_window,
        image_cost => DEFAULT_IMAGE_COST,
    }
}

crate::native::patterns::compiled!(
    QUOTA_WORDS_PATTERN,
    r#"\b(?:output\s+(?:limits?|tokens?)|tokens?\s*(?:per\s+minute|/\s*min(?:ute)?)|tpm)\b"#
);

pub const MIN_CONTEXT: usize = 64_000;
pub const MIN_TRIGGER_RATIO: f64 = 0.85;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        abort_on_summary_failure => false,
        enabled => true,
        max_attempts,
        protect_first_n,
        protect_last_n,
        threshold,
        threshold_tokens,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        max_tokens,
    }
    Cfg {
        agent,
        compression,
        model,
    }
    ModelCfg {
        context_length,
    }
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

    #[test]
    fn provider_limits_across_templates_and_boundaries() {
        for limit in [1024, 4096, 65536, 128000, 2_000_000, 10_000_000] {
            for message in [
                format!("maximum context length is {limit} tokens"),
                format!("max_model_len={limit}"),
                format!("prompt is 999999 > {limit} maximum"),
                format!("model supports up to {limit} tokens"),
                format!("contextsize:{limit}"),
                format!("{}token context", limit),
                format!("maximum model length is ({limit})"),
            ] {
                assert_eq!(stated_window(&message), Some(limit), "{message}");
            }
        }
        assert_eq!(stated_window("maximum context length is 1023"), None);
        assert_eq!(stated_window("maximum context length is 10000001"), None);
    }

    #[test]
    fn explicit_context_beats_quota_even_across_lines() {
        for (message, expected) in [
            ("TPM 11000; maximum\ncontext window of 65536", Some(65536)),
            ("output\ntokens limit 8192", None),
            (
                "model context window = 128000; tokens / min 12000",
                Some(128000),
            ),
            ("output limit 8192; unrelated context window 65536", None),
            (
                "prompt is too long: 8192 tokens > 8192 maximum; 4096 TPM",
                Some(8192),
            ),
            (
                "prompt too long: 9000 tokens > 8000 maximum context; 8000 TPM",
                Some(8000),
            ),
            (
                "prompt too long: 9000 tokens > 8000 maximum output tokens",
                None,
            ),
            ("output\nlimit 8192; context limit of 131072", Some(131072)),
            (
                "limit 32000, maximum model length 80000; max_model_len=96000",
                Some(96000),
            ),
        ] {
            assert_eq!(stated_window(message), expected, "{message}");
        }
    }

    #[test]
    fn budget_clamps_reservations_and_retries() {
        for window in [2000, 8192, 64000, 256000, 512000, 2_000_000] {
            for reserve in [0, 1, window - 1, window, window + 1] {
                for ratio in [0.05, 0.5, 0.85, 0.99, 1.0] {
                    let cfg =
                        json!({"agent":{"max_tokens":reserve},"compression":{"threshold":ratio}});
                    let p = CompactionPolicy::from_config(&cfg, Some(window), None, 1500);
                    assert!((1..=window).contains(&p.input_window));
                    assert!(p.input_window == 1 || (1..p.input_window).contains(&p.threshold));
                    assert!(p.soft_ceiling() >= p.tail_budget && p.tail_budget > 0);
                    assert!(p.max_summary_tokens() <= 10000);
                }
            }
        }
    }
}
