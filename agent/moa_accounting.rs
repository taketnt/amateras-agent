use serde_json::Value;
pub fn positive_finite_usd(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite() && *v > 0.)
}
#[derive(Default, Clone, Debug)]
pub struct Spend {
    pub total_tokens: u64,
    pub reasoning_tokens: u64,
    pub cost_usd: Option<f64>,
}
impl Spend {
    pub fn has_token_usage(&self) -> bool {
        self.total_tokens > 0 || self.reasoning_tokens > 0
    }
    pub fn record(&mut self, usage: &Value) {
        self.total_tokens = self
            .total_tokens
            .saturating_add(usage["total_tokens"].as_u64().unwrap_or_default());
        self.reasoning_tokens = self
            .reasoning_tokens
            .saturating_add(usage["reasoning_tokens"].as_u64().unwrap_or_default());
        if let Some(cost) = positive_finite_usd(&usage["cost_usd"]) {
            self.cost_usd = Some((self.cost_usd.unwrap_or_default() + cost).min(f64::MAX))
        }
    }
    pub fn consume(&mut self) -> Self {
        std::mem::take(self)
    }
}
