//! Normalize provider token counters. No pricing lookup or credential access.
use crate::persistence::conversation::usage::TokenCounts;
use serde_json::Value;

#[derive(Default, Clone, Debug, PartialEq)]
pub struct CanonicalUsage {
    pub tokens: TokenCounts,
    pub cache_reported: bool,
    pub cache_write_reported: bool,
    pub prompt_reported: bool,
    pub cache_write_by_ttl: Vec<(&'static str, i64)>,
}

impl CanonicalUsage {
    pub fn prompt_tokens(&self) -> i64 {
        self.tokens
            .input_tokens
            .saturating_add(self.tokens.cache_read_tokens)
            .saturating_add(self.tokens.cache_write_tokens)
    }
    pub fn total_tokens(&self) -> i64 {
        self.prompt_tokens()
            .saturating_add(self.tokens.output_tokens)
    }
    pub fn has_token_usage(&self) -> bool {
        self.total_tokens() > 0 || self.tokens.reasoning_tokens > 0
    }
    pub fn add(&mut self, other: &Self) {
        let a = &mut self.tokens;
        let b = &other.tokens;
        a.input_tokens = a.input_tokens.saturating_add(b.input_tokens);
        a.output_tokens = a.output_tokens.saturating_add(b.output_tokens);
        a.cache_read_tokens = a.cache_read_tokens.saturating_add(b.cache_read_tokens);
        a.cache_write_tokens = a.cache_write_tokens.saturating_add(b.cache_write_tokens);
        a.reasoning_tokens = a.reasoning_tokens.saturating_add(b.reasoning_tokens);
        self.cache_reported |= other.cache_reported;
        self.cache_write_reported |= other.cache_write_reported;
        self.prompt_reported |= other.prompt_reported;
        for &(tier, count) in &other.cache_write_by_ttl {
            if let Some((_, n)) = self
                .cache_write_by_ttl
                .iter_mut()
                .find(|(key, _)| *key == tier)
            {
                *n = n.saturating_add(count);
            } else {
                self.cache_write_by_ttl.push((tier, count));
            }
        }
    }
}

pub fn has_chat_usage_counts(u: &Value) -> bool {
    let mut any = false;
    for field in [
        "prompt_tokens",
        "input_tokens",
        "completion_tokens",
        "output_tokens",
    ] {
        if u[field].is_null() {
            continue;
        }
        if u[field].as_i64().is_none_or(|v| v < 0) {
            return false;
        }
        any = true;
    }
    any
}

fn count(u: &Value, paths: &[&str]) -> Option<i64> {
    let mut zero = None;
    for path in paths {
        if let Some(n) = u.pointer(path).and_then(Value::as_i64).filter(|n| *n >= 0) {
            if n > 0 {
                return Some(n);
            }
            zero = Some(0);
        }
    }
    zero
}

pub fn normalize_usage(u: &Value, provider: &str, mode: &str) -> CanonicalUsage {
    let anthropic = provider.trim().eq_ignore_ascii_case("anthropic")
        || mode.trim().eq_ignore_ascii_case("anthropic_messages");
    let codex = mode.trim().eq_ignore_ascii_case("codex_responses");
    let (prompt, out, read, write) = if anthropic {
        (
            count(u, &["/input_tokens"]),
            count(u, &["/output_tokens"]),
            count(u, &["/cache_read_input_tokens"]),
            count(u, &["/cache_creation_input_tokens"]),
        )
    } else if codex {
        (
            count(u, &["/input_tokens"]),
            count(u, &["/output_tokens"]),
            count(u, &["/input_tokens_details/cached_tokens"]),
            count(
                u,
                &[
                    "/input_tokens_details/cache_write_tokens",
                    "/input_tokens_details/cache_creation_tokens",
                ],
            ),
        )
    } else {
        (
            count(u, &["/prompt_tokens", "/input_tokens"]),
            count(u, &["/completion_tokens", "/output_tokens"]),
            count(
                u,
                &[
                    "/prompt_tokens_details/cached_tokens",
                    "/cache_read_input_tokens",
                    "/prompt_cache_hit_tokens",
                    "/cached_tokens",
                ],
            ),
            count(
                u,
                &[
                    "/prompt_tokens_details/cache_write_tokens",
                    "/prompt_tokens_details/cache_creation_input_tokens",
                    "/cache_creation_input_tokens",
                    "/cache_write_tokens",
                ],
            ),
        )
    };
    let output_tokens = out.unwrap_or(0);
    let reasoning_tokens = count(
        u,
        &[
            "/output_tokens_details/reasoning_tokens",
            "/completion_tokens_details/reasoning_tokens",
            "/output_tokens_details/thinking_tokens",
        ],
    )
    .unwrap_or(0);
    let cache_read_tokens = read.unwrap_or(0);
    let cache_write_tokens = write.unwrap_or(0);
    let cached = cache_read_tokens.saturating_add(cache_write_tokens);
    let total = prompt.unwrap_or(0);
    let separate = anthropic
        || !codex
            && cached > 0
            && cached != reasoning_tokens
            && u["total_tokens"].as_i64()
                == Some(total.saturating_add(cached).saturating_add(output_tokens));
    let input_tokens = if separate {
        total
    } else {
        total.saturating_sub(cached).max(0)
    };
    let cache_write_by_ttl = [
        ("5m", "/cache_creation/ephemeral_5m_input_tokens"),
        ("1h", "/cache_creation/ephemeral_1h_input_tokens"),
        (
            "30m",
            "/input_tokens_details/cache_write_tokens_details/ttl_30m_tokens",
        ),
        (
            "12h",
            "/input_tokens_details/cache_write_tokens_details/ttl_12h_tokens",
        ),
    ]
    .into_iter()
    .filter_map(|(key, path)| count(u, &[path]).filter(|n| *n > 0).map(|n| (key, n)))
    .collect();
    CanonicalUsage {
        tokens: TokenCounts {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            reasoning_tokens,
        },
        cache_reported: read.is_some(),
        cache_write_reported: write.is_some(),
        prompt_reported: prompt.is_some(),
        cache_write_by_ttl,
    }
}
/// The request, rather than the model's generated text, supplies the rate
/// card. Missing prices for nonzero token categories make the cost unknown.
fn estimated_usd(
    counts: &crate::persistence::conversation::usage::TokenCounts,
    rates: &Value,
) -> Option<f64> {
    let mut total = 0.;
    for (count, key) in [
        (counts.input_tokens, "input_cost_per_million"),
        (counts.output_tokens, "output_cost_per_million"),
        (counts.cache_read_tokens, "cache_read_cost_per_million"),
        (counts.cache_write_tokens, "cache_write_cost_per_million"),
    ] {
        if count <= 0 {
            continue;
        }
        let rate = number(&rates[key])?;
        if rate < 0. {
            return None;
        }
        total += rate * (count as f64 / 1_000_000.);
    }
    (total.is_finite()).then_some(total)
}
fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}

/// One estimate shared by the empty-response guard and the usage ledger.
/// A free response with a quoted zero is distinct from an unknown price.
pub(crate) fn response_cost(raw: &Value, usage: &CanonicalUsage, options: &Value) -> Option<f64> {
    if let Some(amount) = ["cost_usd", "cost"]
        .into_iter()
        .find_map(|k| number(&raw[k]).filter(|v| *v >= 0.))
    {
        return Some(amount);
    }
    if usage.total_tokens() == 0 {
        return None;
    }
    let rates = options
        .get("pricing")
        .unwrap_or(&options["profile"]["pricing"]);
    estimated_usd(&usage.tokens, rates)
}

pub fn lookup_snapshot_provider_aliases(key: &str) -> Option<&'static str> {
    match key {
        "anthropic" => Some("anthropic"),
        "openai" | "openai-api" => Some("openai"),
        "minimax" => Some("minimax"),
        "minimax-cn" => Some("minimax-cn"),
        _ => None,
    }
}

pub fn lookup_models_dev_direct_hosts(key: &str) -> Option<&'static str> {
    match key {
        "openai" => Some("openai.com"),
        "xai" => Some("x.ai"),
        "anthropic" => Some("anthropic.com"),
        "google" => Some("googleapis.com"),
        "deepseek" => Some("deepseek.com"),
        "xiaomi" => Some("xiaomimimo.com"),
        _ => None,
    }
}

pub const ORDERED_PER_RESPONSE_FIELDS: &[&str] = &[
    "raw_usage",
    "cache_write_by_ttl",
    "cache_reported",
    "cache_write_reported",
    "prompt_reported",
];

pub fn matches_google_provider_names(value: &str) -> bool {
    matches!(
        value,
        "google"
            | "gemini"
            | "vertex"
            | "google-gemini"
            | "google-ai-studio"
            | "google-vertex"
            | "vertex-ai"
    )
}

crate::native::inputs::selectors! {
    @module membership;
    Rejected {
        request ["request"],
    }
}

crate::native::inputs::assign! {
    Charges {
        set_request ["request"],
    }
}
