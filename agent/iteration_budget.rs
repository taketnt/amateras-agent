use std::sync::Mutex;
pub fn normalize_budget_warning_ratio(value: &serde_json::Value) -> Option<f64> {
    let ratio = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())?;
    (ratio > 0.0 && ratio < 1.0).then_some(ratio)
}
pub struct IterationBudget {
    max_total: usize,
    used: Mutex<usize>,
}
impl IterationBudget {
    pub fn new(max_total: usize) -> Self {
        Self {
            max_total,
            used: Mutex::new(0),
        }
    }
    pub fn consume(&self) -> bool {
        let mut n = self.used.lock().unwrap();
        if *n >= self.max_total {
            return false;
        }
        *n += 1;
        true
    }
    pub fn refund(&self) {
        let mut n = self.used.lock().unwrap();
        *n = n.saturating_sub(1)
    }
    pub fn used(&self) -> usize {
        *self.used.lock().unwrap()
    }
    pub fn remaining(&self) -> usize {
        self.max_total.saturating_sub(self.used())
    }
    pub fn allows_another_model_call(
        &self,
        calls: usize,
        max_iterations: usize,
        grace: bool,
    ) -> bool {
        grace || (calls < max_iterations && self.remaining() > 0)
    }
}
