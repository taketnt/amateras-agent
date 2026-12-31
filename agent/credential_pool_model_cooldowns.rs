use super::{credential_pool_errors::Kind, credential_pool_timestamps::absolute};
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Clone, Default)]
pub struct Cooldowns(BTreeMap<String, (f64, Option<Kind>)>);
impl Cooldowns {
    pub fn merge(&mut self, row: &Value) {
        for (model, value) in row["model_cooldowns"].as_object().into_iter().flatten() {
            if let Some(deadline) = absolute(value) {
                let kind = row["model_cooldown_kinds"][model]
                    .as_str()
                    .and_then(Kind::parse);
                if self.0.get(model).is_none_or(|(old, _)| deadline >= *old) {
                    self.0.insert(model.clone(), (deadline, kind));
                }
            }
        }
    }
    pub fn until(&self, model: &str, now: f64) -> Option<f64> {
        self.0.get(model).map(|v| v.0).filter(|t| *t > now)
    }
    pub fn record(&mut self, model: &str, now: f64, deadline: f64, kind: Kind, usage_window: bool) {
        if model.is_empty() || !deadline.is_finite() || deadline <= now {
            return;
        }
        let days = match kind {
            Kind::Entitlement => 365.,
            _ if usage_window => 32.,
            _ => 8.,
        };
        let capped = deadline.min(now + 86400. * days);
        if self.until(model, now).is_none_or(|t| t <= capped) {
            self.0.insert(model.into(), (capped, Some(kind)));
        }
    }
    pub fn snapshot(&self, now: f64) -> Value {
        let mut row = json!({"model_cooldowns":{},"model_cooldown_kinds":{}});
        for (model, (until, kind)) in &self.0 {
            if *until > now {
                row["model_cooldowns"][model] = json!(until);
                if let Some(k) = kind {
                    row["model_cooldown_kinds"][model] = json!(k.word())
                }
            }
        }
        row
    }
}

pub const ORDERED_USAGE_LIMIT_MESSAGE_TOKENS: &[&str] =
    &["usage limit reached", "usage limit has been reached"];

pub fn matches_account_wide_plan_windows(value: &str) -> bool {
    matches!(value, "five_hour" | "seven_day")
}

pub const ORDERED_USAGE_LIMIT_REASON_TOKENS: &[&str] = &["usage_limit_reached", "gousagelimit"];
