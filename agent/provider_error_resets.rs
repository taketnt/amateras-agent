//! Provider timing evidence. Account reset instants do not authorize an automatic retry.
use serde_json::Value;
pub fn header<'a>(headers: &'a Value, name: &str) -> Option<&'a Value> {
    headers
        .as_object()?
        .iter()
        .find_map(|(k, v)| k.eq_ignore_ascii_case(name).then_some(v))
}
pub fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.)
}
pub fn absolute(v: &Value) -> Option<f64> {
    if let Some(n) = number(v) {
        return Some(if n >= 1e12 { n / 1000. } else { n });
    }
    let text = v.as_str()?.trim();
    crate::cron::jobs_time::parse_aware(text)
        .or_else(|| super::retry_utils::http_date_timestamp(text))
}
pub fn duration(text: &str) -> Option<f64> {
    let raw = text.trim().to_ascii_lowercase();
    if let Ok(n) = raw.parse::<f64>() {
        return (n >= 0. && n.is_finite()).then_some(n);
    }
    let mut rest = raw.as_str();
    let mut sum = 0.;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let (num, suffix) = rest.split_at(end);
        if num.starts_with('.') || num.ends_with('.') {
            return None;
        }
        let n = num.parse::<f64>().ok()?;
        let (unit, factor) = [("ms", 0.001), ("s", 1.), ("m", 60.), ("h", 3600.)]
            .into_iter()
            .find(|(unit, _)| suffix.starts_with(unit))?;
        sum += n * factor;
        rest = &suffix[unit.len()..]
    }
    sum.is_finite().then_some(sum)
}
pub fn header_delay(v: &Value, now: f64) -> Option<f64> {
    number(v)
        .or_else(|| duration(v.as_str()?))
        .or_else(|| absolute(v).map(|t| t - now))
        .filter(|n| *n > 0.)
}
pub fn body_reset(body: &Value, now: f64, keep_expired: bool) -> Option<(f64, f64)> {
    for k in ["resets_at", "reset_at"] {
        if let Some(t) = absolute(&body[k]) {
            if keep_expired || t > now {
                return Some((t, (t - now).max(0.)));
            }
        }
    }
    let delta = number(&body["resets_in_seconds"])?;
    (delta > 0. || keep_expired).then_some((now + delta, delta))
}
pub fn unified_status(headers: &Value) -> Option<String> {
    header(headers, "anthropic-ratelimit-unified-status")?
        .as_str()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}
pub fn vendor_reset(headers: &Value, now: f64) -> Option<f64> {
    for key in [
        "x-ratelimit-reset-requests",
        "x-ratelimit-reset-tokens",
        "anthropic-ratelimit-requests-reset",
        "anthropic-ratelimit-tokens-reset",
    ] {
        if let Some(delay) = header(headers, key).and_then(|v| header_delay(v, now)) {
            return Some(now + delay);
        }
    }
    if !matches!(
        unified_status(headers).as_deref(),
        Some("blocked" | "rejected")
    ) {
        return None;
    }
    [
        "anthropic-ratelimit-unified-5h-reset",
        "anthropic-ratelimit-unified-7d-reset",
    ]
    .iter()
    .filter_map(|k| absolute(header(headers, k)?))
    .filter(|t| *t > now)
    .min_by(f64::total_cmp)
}

crate::native::patterns::compiled!(DURATION_COMPONENT_PATTERN, r#"(\d+(?:\.\d+)?)(ms|h|m|s)"#);

crate::native::inputs::fields! {
    Payload {
        resets_in_seconds,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Context {
        reset_at ["reset_at"],
    }
}

crate::native::inputs::assign! {
    Context {
        set_account_window_open ["account_window_open"] => true,
        set_reset_at ["reset_at"],
    }
}
