//! Estimate the marked prefix and its in-flight validity without touching the provider.
use super::replay::{carries_marker, has_cache_markers};
use serde_json::Value;
pub fn ttl_seconds(tier: &str) -> Option<f64> {
    match tier {
        "5m" => Some(300.0),
        "30m" => Some(1800.0),
        "1h" => Some(3600.0),
        "12h" => Some(43200.0),
        _ => None,
    }
}
pub fn in_flight_window(
    proven: bool,
    marker_ttl: Option<&str>,
    requested: Option<&str>,
    known: Option<&str>,
    sent_at: f64,
) -> Option<(f64, f64)> {
    if !sent_at.is_finite() || sent_at < 0.0 || (!proven && marker_ttl.is_none()) {
        return None;
    }
    let ttl = ttl_seconds(requested.or(marker_ttl).or(known)?)?;
    Some((sent_at + ttl, ttl))
}
pub fn request_split(api: &Value, estimate: impl Fn(&[Value]) -> u64) -> (u64, u64) {
    let messages = api["messages"].as_array().map_or(&[][..], Vec::as_slice);
    let tools = api["tools"].as_array().map_or(&[][..], Vec::as_slice);
    let system = &api["system"];
    let mut head = estimate(tools);
    if !system.is_null() && system != "" && !system.as_array().is_some_and(Vec::is_empty) {
        head = head.saturating_add(estimate(std::slice::from_ref(system)));
    }
    if !has_cache_markers(api) {
        return (head.saturating_add(estimate(messages)), 0);
    }
    let cut = messages
        .iter()
        .rposition(carries_marker)
        .map_or(0, |i| i + 1);
    (
        head.saturating_add(estimate(&messages[..cut])),
        estimate(&messages[cut..]),
    )
}

crate::native::inputs::fields! {
    ApiKwargs {
        messages || [],
        system,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Value {
        cache_control ["cache_control"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Facts {
        marker_ttl,
        sent_at,
    }
}

crate::native::inputs::checks! {
    Facts {
        marker_ttl_is_null ["marker_ttl"] eq => null,
    }
}
