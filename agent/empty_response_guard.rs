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
