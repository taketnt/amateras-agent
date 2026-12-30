//! Detect consecutive empty completions. Usage and pricing are provider-supplied estimates.
use serde_json::Value;
pub const DEFAULT_EMPTY_RETRY_BUDGET: usize = 3;
pub const REDUCED_EMPTY_RETRY_BUDGET: usize = 1;
pub const DEFAULT_COST_THRESHOLD_USD: f64 = 0.25;
pub const DEFAULT_GUARD_ENABLED: bool = true;

pub fn resolve_guard_settings(section: &Value) -> (bool, f64) {
    let enabled = match &section["enabled"] {
        Value::Bool(b) => *b,
        Value::String(s) => !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        ),
        _ => DEFAULT_GUARD_ENABLED,
    };
    let raw = &section["cost_threshold_usd"];
    let threshold = raw
        .as_f64()
        .or_else(|| raw.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
        .unwrap_or(DEFAULT_COST_THRESHOLD_USD);
    (enabled, threshold)
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: u64,
    pub amount_usd: Option<f64>,
}

impl Usage {
    fn cost(self) -> Option<f64> {
        self.amount_usd.filter(|n| n.is_finite() && *n > 0.0)
    }
}

#[derive(Debug, Clone)]
pub struct EmptyAttempt {
    pub model: String,
    pub provider: String,
    pub finish_reason: String,
    pub usage_present: bool,
    pub zero_output: bool,
    pub observed_generation: bool,
}

impl EmptyAttempt {
    pub fn signature(&self) -> (&str, &str, &str) {
        (&self.model, &self.provider, &self.finish_reason)
    }
}

#[derive(Debug)]
pub struct EmptyResponseGuard {
    enabled: bool,
    threshold: f64,
    attempts: Vec<EmptyAttempt>,
    streak_cost: f64,
}

impl Default for EmptyResponseGuard {
    fn default() -> Self {
        Self::new(&Value::Null)
    }
}

impl EmptyResponseGuard {
    pub fn new(section: &Value) -> Self {
        let (enabled, threshold) = resolve_guard_settings(section);
        Self {
            enabled,
            threshold,
            attempts: Vec::new(),
            streak_cost: 0.0,
        }
    }

    pub fn guard_enabled(&self) -> bool {
        self.enabled
    }

    pub fn attempts(&self) -> &[EmptyAttempt] {
        &self.attempts
    }

    /// Call before incrementing retries. Zero resets the streak.
    pub fn record_empty_attempt(
        &mut self,
        retries: usize,
        model: &str,
        provider: &str,
        finish_reason: &str,
        usage: Option<Usage>,
        observed_generation: bool,
    ) {
        if retries == 0 {
            self.attempts.clear();
            self.streak_cost = 0.0;
        }
        let usage = usage.unwrap_or_default();
        let usage_present = usage.prompt_tokens > 0 && usage.output_tokens.is_some();
        let zero_output =
            usage_present && usage.output_tokens == Some(0) && usage.reasoning_tokens == 0;
        self.attempts.push(EmptyAttempt {
            model: model.into(),
            provider: provider.into(),
            finish_reason: finish_reason.into(),
            usage_present,
            zero_output,
            observed_generation,
        });
        self.streak_cost += usage.cost().unwrap_or_default();
    }

    pub fn deterministic_empty(&self) -> bool {
        let a = &self.attempts;
        self.enabled
            && a.len() >= 2
            && a.iter().all(|v| v.signature() == a[0].signature())
            && (a.iter().all(|v| v.usage_present && v.zero_output)
                || a.iter().all(|v| !v.usage_present && !v.observed_generation))
    }

    pub fn empty_retry_budget(&self, usage: Option<Usage>) -> usize {
        if self.enabled
            && usage
                .and_then(Usage::cost)
                .is_some_and(|v| v >= self.threshold)
        {
            REDUCED_EMPTY_RETRY_BUDGET
        } else {
            DEFAULT_EMPTY_RETRY_BUDGET
        }
    }

    pub fn streak_cost_usd(&self) -> Option<f64> {
        (self.streak_cost > 0.0).then_some(self.streak_cost)
    }
}

impl super::turn_empty_response::EmptyGuard for EmptyResponseGuard {
    type Usage = Usage;
    fn record_empty_attempt(
        &mut self,
        retries: usize,
        model: &str,
        provider: &str,
        finish: &str,
        usage: Option<Usage>,
        generated: bool,
    ) {
        Self::record_empty_attempt(self, retries, model, provider, finish, usage, generated)
    }
    fn empty_retry_budget(&self, usage: Option<Usage>) -> usize {
        Self::empty_retry_budget(self, usage)
    }
    fn deterministic_empty(&self) -> bool {
        Self::deterministic_empty(self)
    }
    fn streak_cost_usd(&self) -> Option<f64> {
        Self::streak_cost_usd(self)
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
    (total > 0. && total.is_finite()).then_some(total)
}
fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}

/// Per-response metadata for empty retry decisions. No raw response,
/// provider credentials or per-request prices need to survive intake.
#[derive(Default, Debug)]
pub struct EmptyContext {
    pub model: String,
    pub provider: String,
    pub usage: Option<Usage>,
}

impl EmptyContext {
    pub fn from_response(response: &Value, options: &Value) -> Self {
        let field = |key: &str| {
            options[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| response[key].as_str())
                .unwrap_or_default()
                .to_owned()
        };
        let model = field("model");
        let provider = field("provider");
        let mode = options["api_mode"].as_str().unwrap_or("chat_completions");
        let usage = response
            .get("usage")
            .filter(|raw| raw.is_object())
            .map(|raw| {
                let canonical = super::usage_pricing::normalize_usage(raw, &provider, mode);
                let counts = &canonical.tokens;
                let output_reported = raw["output_tokens"].as_i64().is_some_and(|v| v >= 0)
                    || (mode != "codex_responses"
                        && mode != "anthropic_messages"
                        && !provider.eq_ignore_ascii_case("anthropic")
                        && raw["completion_tokens"].as_i64().is_some_and(|v| v >= 0));
                let reported = ["cost_usd", "cost"]
                    .into_iter()
                    .find_map(|key| number(&raw[key]).filter(|n| *n >= 0.));
                let rates = options
                    .get("pricing")
                    .unwrap_or(&options["profile"]["pricing"]);
                Usage {
                    prompt_tokens: canonical.prompt_tokens().max(0) as u64,
                    output_tokens: output_reported.then_some(counts.output_tokens.max(0) as u64),
                    reasoning_tokens: counts.reasoning_tokens.max(0) as u64,
                    amount_usd: reported.or_else(|| estimated_usd(counts, rates)),
                }
            });
        Self {
            model,
            provider,
            usage,
        }
    }
}

#[cfg(test)]
mod empty_guard_tests {
    use super::*;
    use serde_json::json;
    fn usage(u: Value, o: Value) -> Usage {
        EmptyContext::from_response(&json!({"usage":u}), &o)
            .usage
            .unwrap()
    }
    fn record(g: &mut EmptyResponseGuard, n: usize, u: Option<Usage>, generated: bool) {
        g.record_empty_attempt(n, "demo", "local", "stop", u, generated);
    }

    #[test]
    fn malformed_sections_use_defaults() {
        for v in [
            Value::Null,
            json!(1),
            json!({"enabled":0,"cost_threshold_usd":"NaN"}),
            json!({"cost_threshold_usd":-1}),
            json!({"cost_threshold_usd":"inf"}),
        ] {
            assert_eq!(resolve_guard_settings(&v), (true, 0.25));
        }
    }
    #[test]
    fn quoted_settings() {
        for off in ["0", " OFF ", "False", "no"] {
            assert_eq!(
                resolve_guard_settings(&json!({"enabled":off,"cost_threshold_usd":"0.80"})),
                (false, 0.8)
            );
        }
    }
    #[test]
    fn model_and_provider_come_from_route_first() {
        let response = json!({"model":"reported","provider":"remote"});
        let c =
            EmptyContext::from_response(&response, &json!({"model":"route","provider":"local"}));
        assert_eq!(c.model, "route");
        assert_eq!(c.provider, "local");
        assert!(c.usage.is_none());
        assert_eq!(
            EmptyContext::from_response(&response, &Value::Null).model,
            "reported"
        );
    }
    #[test]
    fn zero_output_is_distinct_from_unknown() {
        for value in [Value::Null, json!(-2), json!("0"), json!(u64::MAX)] {
            let u = usage(
                json!({"prompt_tokens":3,"completion_tokens":value}),
                Value::Null,
            );
            assert_eq!(u.output_tokens, None);
        }
        let u = usage(
            json!({"prompt_tokens":3,"completion_tokens":0}),
            Value::Null,
        );
        assert_eq!((u.prompt_tokens, u.output_tokens), (3, Some(0)));
    }
    #[test]
    fn anthropic_cached_usage_counts_as_input() {
        let u = usage(
            json!({"input_tokens":20,"cache_read_input_tokens":30,"cache_creation_input_tokens":10,"output_tokens":0}),
            json!({"provider":"anthropic"}),
        );
        assert_eq!((u.prompt_tokens, u.output_tokens), (60, Some(0)));
    }
    #[test]
    fn reasoning_tokens_prevent_early_stop() {
        let u = usage(
            json!({"input_tokens":10,"output_tokens":0,"output_tokens_details":{"reasoning_tokens":12}}),
            json!({"api_mode":"codex_responses"}),
        );
        let mut g = EmptyResponseGuard::default();
        for n in 0..2 {
            record(&mut g, n, Some(u), true);
        }
        assert_eq!(u.reasoning_tokens, 12);
        assert!(!g.deterministic_empty());
    }
    #[test]
    fn two_zero_output_attempts_stop() {
        let u = usage(
            json!({"prompt_tokens":3,"completion_tokens":0}),
            Value::Null,
        );
        let mut g = EmptyResponseGuard::default();
        record(&mut g, 0, Some(u), false);
        assert!(!g.deterministic_empty());
        record(&mut g, 1, Some(u), false);
        assert!(g.deterministic_empty());
    }
    #[test]
    fn no_usage_and_no_observed_generation_stop() {
        let mut g = EmptyResponseGuard::default();
        record(&mut g, 0, None, false);
        record(&mut g, 1, None, false);
        assert!(g.deterministic_empty());
        record(&mut g, 2, None, true);
        assert!(!g.deterministic_empty());
    }
    #[test]
    fn mixed_evidence_keeps_normal_budget() {
        let mut g = EmptyResponseGuard::default();
        record(&mut g, 0, None, false);
        record(
            &mut g,
            1,
            Some(Usage {
                prompt_tokens: 2,
                output_tokens: Some(0),
                ..Default::default()
            }),
            false,
        );
        assert!(!g.deterministic_empty());
    }
    #[test]
    fn signature_changes_break_determinism() {
        for (model, provider, finish) in [
            ("new", "local", "stop"),
            ("demo", "new", "stop"),
            ("demo", "local", "end_turn"),
        ] {
            let mut g = EmptyResponseGuard::default();
            record(&mut g, 0, None, false);
            g.record_empty_attempt(1, model, provider, finish, None, false);
            assert!(!g.deterministic_empty());
        }
    }
    #[test]
    fn reported_cost_has_priority_over_estimate() {
        let u = usage(
            json!({"prompt_tokens":1000000,"cost_usd":"0.25"}),
            json!({"pricing":{"input_cost_per_million":4}}),
        );
        let g = EmptyResponseGuard::default();
        assert_eq!(u.amount_usd, Some(0.25));
        assert_eq!(g.empty_retry_budget(Some(u)), 1);
        assert_eq!(
            g.empty_retry_budget(Some(Usage {
                amount_usd: Some(0.249),
                ..u
            })),
            3
        );
    }
    #[test]
    fn rates_apply_to_uncached_input_and_cache_separately() {
        let u = usage(
            json!({"prompt_tokens":1000000,"completion_tokens":100000,"prompt_tokens_details":{"cached_tokens":500000}}),
            json!({"profile":{"pricing":{"input_cost_per_million":"2","cache_read_cost_per_million":1,"output_cost_per_million":5}}}),
        );
        assert_eq!(u.amount_usd, Some(2.0));
    }
    #[test]
    fn unknown_rate_does_not_price_a_partial_bill() {
        let u = usage(
            json!({"input_tokens":100,"output_tokens":20}),
            json!({"pricing":{"input_cost_per_million":9}}),
        );
        assert_eq!(u.amount_usd, None);
    }
    #[test]
    fn bad_and_zero_cost_do_not_reduce_budget() {
        for price in [
            json!(-1),
            json!(0),
            json!("nan"),
            json!("inf"),
            json!(false),
        ] {
            let u = usage(json!({"cost":price}), Value::Null);
            assert_eq!(EmptyResponseGuard::default().empty_retry_budget(Some(u)), 3);
        }
    }
    #[test]
    fn disabled_guard_still_counts_cost() {
        let mut g = EmptyResponseGuard::new(&json!({"enabled":false}));
        let u = usage(json!({"cost":1}), Value::Null);
        record(&mut g, 0, Some(u), false);
        record(&mut g, 1, Some(u), false);
        assert_eq!(g.empty_retry_budget(Some(u)), 3);
        assert!(!g.deterministic_empty());
        assert_eq!(g.streak_cost_usd(), Some(2.));
    }
    #[test]
    fn new_streak_resets_estimates() {
        let mut g = EmptyResponseGuard::default();
        record(
            &mut g,
            0,
            Some(usage(json!({"cost":0.25}), Value::Null)),
            false,
        );
        record(&mut g, 0, None, false);
        assert!(g.streak_cost_usd().is_none());
        assert_eq!(g.attempts().len(), 1);
    }
}
