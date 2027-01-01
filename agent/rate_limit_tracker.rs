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

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct RateLimitBucket {
        limit: i64 => 0,
        remaining: i64 => 0,
        reset_seconds: f64 => 0.0,
        captured_at: f64 => 0.0,
    }
}

crate::native::records::snapshot! {
    pub struct RateLimitState {
        requests_min [nested]: RateLimitBucket => {},
        requests_hour [nested]: RateLimitBucket => {},
        tokens_min [nested]: RateLimitBucket => {},
        tokens_hour [nested]: RateLimitBucket => {},
        captured_at:f64 => 0.0,
        provider: String => "",
    }
}
impl RateLimitBucket {
    pub fn used(&self) -> i64 {
        self.limit.saturating_sub(self.remaining).max(0)
    }
    pub fn usage_pct(&self) -> f64 {
        if self.limit > 0 {
            self.used() as f64 / self.limit as f64 * 100.
        } else {
            0.
        }
    }
    pub fn remaining_seconds_now(&self, now: f64) -> f64 {
        (self.reset_seconds - (now - self.captured_at)).max(0.)
    }
}
impl RateLimitState {
    pub fn has_data(&self) -> bool {
        self.captured_at > 0.
    }
    pub fn age_seconds(&self, now: f64) -> f64 {
        if self.has_data() {
            now - self.captured_at
        } else {
            f64::INFINITY
        }
    }
    pub fn from_headers(headers: &Value, provider: &str, now: f64) -> Option<Self> {
        let data = parse(headers, provider, now)?;
        let [requests_min, requests_hour, tokens_min, tokens_hour] =
            data.buckets.map(|b| RateLimitBucket {
                limit: b.limit.min(i64::MAX as u64) as i64,
                remaining: b.remaining.min(i64::MAX as u64) as i64,
                reset_seconds: b.reset_seconds,
                captured_at: data.captured_at,
            });
        Some(Self {
            requests_min,
            requests_hour,
            tokens_min,
            tokens_hour,
            captured_at: data.captured_at,
            provider: data.provider,
        })
    }
}
