use super::provider_error_resets::{header, header_delay, number};
use serde_json::{json, Value};
#[derive(Clone, Debug, Default)]
pub struct Bucket {
    pub limit: u64,
    pub remaining: u64,
    pub reset_seconds: f64,
}
impl Bucket {
    pub fn used(&self) -> u64 {
        self.limit.saturating_sub(self.remaining)
    }
    pub fn percent(&self) -> f64 {
        if self.limit == 0 {
            0.
        } else {
            100. * self.used() as f64 / self.limit as f64
        }
    }
}
pub struct State {
    pub captured_at: f64,
    pub provider: String,
    pub buckets: [Bucket; 4],
}
const TAGS: [&str; 4] = ["requests", "requests-1h", "tokens", "tokens-1h"];
pub fn parse(headers: &Value, provider: &str, now: f64) -> Option<State> {
    if !headers
        .as_object()?
        .keys()
        .any(|k| k.to_ascii_lowercase().starts_with("x-ratelimit-"))
    {
        return None;
    }
    let buckets = TAGS.map(|tag| {
        let get = |field: &str| header(headers, &format!("x-ratelimit-{field}-{tag}"));
        let count = |field| get(field).and_then(number).unwrap_or_default() as u64;
        Bucket {
            limit: count("limit"),
            remaining: count("remaining"),
            reset_seconds: get("reset")
                .and_then(|v| header_delay(v, now))
                .unwrap_or_default(),
        }
    });
    Some(State {
        captured_at: now,
        provider: provider.into(),
        buckets,
    })
}
impl State {
    pub fn report(&self, now: f64) -> Value {
        let age = (now - self.captured_at).max(0.);
        let mut out = json!({"age_seconds":age,"provider":self.provider,"windows":{}});
        for (tag, b) in TAGS.iter().zip(&self.buckets) {
            if b.limit > 0 {
                out["windows"][*tag] = json!({"limit":b.limit,"used":b.used(),"remaining":b.remaining,"usage_pct":b.percent(),"warning":b.percent()>=80.,"resets_in":(b.reset_seconds-age).max(0.)})
            }
        }
        out
    }
}

crate::native::records::record! {
    pub struct RateLimitBucket {
        limit: i64 => 0,
        remaining: i64 => 0,
        reset_seconds: f64 => 0.0,
        captured_at: f64 => 0.0,
    }
}
