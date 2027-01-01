//! Display supplied local usage snapshots without refreshing an account.
use crate::cron::jobs_time::{parse_aware, utc_iso};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const BAR_WIDTH: usize = 10;

pub fn usage_display_config(policy: &Value) -> Value {
    let mut result = json!({});
    if policy["display_mode"] == "persistent" {
        for key in [
            "display_mode",
            "precision",
            "warn_used_percent",
            "danger_used_percent",
            "show_unavailable",
            "summary_label",
        ] {
            if !policy[key].is_null() {
                result[key] = policy[key].clone();
            }
        }
    }
    result
}

pub fn wire_usage_windows(snapshot: &Value) -> Vec<Value> {
    snapshot["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let used = row["used_percent"].as_f64().filter(|n| n.is_finite())?;
            let reset = row["reset_at"]
                .as_str()
                .or_else(|| row["resets_at"].as_str());
            let resets_at = match reset {
                Some(value) => Some(utc_iso(parse_aware(value)?)),
                None => None,
            };
            Some(
                json!({"label":row["label"].as_str(),"scope":row["scope"].as_str(),
            "used_percent":used,"resets_at":resets_at}),
            )
        })
        .collect()
}

pub fn wire_last_known(last: &Value, now: f64, max_age: u64) -> Option<Value> {
    let snapshot = &last["snapshot"];
    let fetched = parse_aware(snapshot["fetched_at"].as_str()?)?;
    let expires = fetched + max_age as f64;
    if !now.is_finite() || fetched > now || expires <= now {
        return None;
    }
    let windows: Vec<_> = wire_usage_windows(snapshot)
        .into_iter()
        .filter(|w| {
            w["resets_at"].is_null()
                || w["resets_at"]
                    .as_str()
                    .and_then(parse_aware)
                    .is_some_and(|t| t > now)
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    Some(
        json!({"windows":windows,"as_of":utc_iso(fetched),"expires_at":utc_iso(expires),
        "reason":last["reason"].as_str(),"retry_at":last["retry_at"].as_str().and_then(parse_aware).map(utc_iso)}),
    )
}

pub fn wire_model_shares(snapshot: &Value) -> Vec<Value> {
    snapshot["model_shares"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let model = row["model_id"]
                .as_str()
                .filter(|m| !m.trim().is_empty() && !m.chars().any(char::is_control))?;
            let percent = row["percent"]
                .as_f64()
                .filter(|n| (0.0..=100.0).contains(n))?;
            Some(json!({"model_id":model,"percent":percent}))
        })
        .collect()
}

pub fn persistent_background_usage(
    policy: &Value,
    snapshot: &Value,
    fresh: bool,
    refresh_failed: bool,
) -> Option<Value> {
    let mut usage = usage_display_config(policy);
    let windows = if snapshot["available"] == false {
        vec![]
    } else {
        wire_usage_windows(snapshot)
    };
    if refresh_failed || fresh && windows.is_empty() {
        usage["unavailable"] = json!(true);
        return (policy["show_unavailable"] == true).then_some(usage);
    }
    if !fresh || windows.is_empty() {
        return None;
    }
    usage["windows"] = Value::Array(windows);
    usage["model_shares"] = Value::Array(wire_model_shares(snapshot));
    Some(usage)
}

pub fn clamp_fraction(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

pub fn gauge_style(left: f64) -> &'static str {
    let value = clamp_fraction(left);
    if value < 0.2 {
        "red"
    } else if value < 0.5 {
        "yellow"
    } else {
        "green"
    }
}

pub fn render_bar(fraction: f64, width: usize) -> String {
    let width = width.min(4096);
    let f = clamp_fraction(fraction);
    let mut filled = (f * width as f64).round_ties_even() as usize;
    if f > 0.0 && filled == 0 {
        filled = 1;
    }
    if f < 1.0 && filled >= width {
        filled = width.saturating_sub(1);
    }
    format!("[{}{}]", "|".repeat(filled), " ".repeat(width - filled))
}

pub fn split_recommended(ids: &[String], featured: &[String]) -> (Vec<String>, Vec<String>) {
    let listed: BTreeSet<_> = ids.iter().cloned().collect();
    let mut seen = BTreeSet::new();
    let head = featured
        .iter()
        .filter(|s| listed.contains(*s) && seen.insert((*s).clone()))
        .cloned()
        .collect();
    let rest = ids.iter().filter(|s| !seen.contains(*s)).cloned().collect();
    (head, rest)
}

pub fn featured_first(ids: &[String], featured: &[String]) -> Vec<String> {
    let (mut head, rest) = split_recommended(ids, featured);
    head.extend(rest);
    head
}

pub fn format_percent_used(fraction: f64) -> String {
    let bp = ((clamp_fraction(fraction) * 1e10).round_ties_even() / 1e6) as u64;
    match bp {
        0 => "0%".into(),
        1..=99 => "<1%".into(),
        _ => format!("{}%", bp / 100),
    }
}

pub fn compact_duration(reset: Option<i64>, now: i64) -> String {
    let seconds = reset.unwrap_or(now).saturating_sub(now).max(0) / 1000;
    let days = seconds / 86400;
    let hours = seconds / 3600 % 24;
    if days > 0 && hours > 0 {
        format!("{days}d {hours}h")
    } else if days > 0 {
        format!("{days}d")
    } else if hours > 0 {
        format!("{hours}h")
    } else if seconds >= 60 {
        format!("{}m", seconds / 60)
    } else {
        String::new()
    }
}

pub fn format_resets_in(reset: Option<i64>, now: i64) -> String {
    let s = compact_duration(reset, now);
    if s.is_empty() {
        "resets soon".into()
    } else {
        format!("resets in {s}")
    }
}

pub fn picker_row_suffix<'a>(row: &'a Value, model: &str) -> &'a str {
    row["model_labels"][model]
        .as_str()
        .filter(|s| !s.chars().any(char::is_control))
        .unwrap_or_default()
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct UsageGauge {
        label: String,
        left_fraction: f64,
        resets_at_ms: Option<i64> => null,
        scope: String => "all",
        title: String => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        logged_in,
    }
}

pub const MAX_USAGE_MULTIPLIER: usize = 100_000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Policy {
        display_mode,
        show_unavailable,
    }
    PricingRow {
        completion,
        prompt,
        usage_multiplier,
    }
    ProviderRow {
        model_labels || {},
        plan_usage,
        usage_free_models,
        usage_multipliers,
    }
}

crate::native::inputs::required! {
    Policy {
        fetch_mode,
    }
    Row {
        resets_at,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Status {
        logged_in ["logged_in"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Basis {
        name_or_model_id ["name", "model_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Basis {
        model_id || "",
        name,
    }
    Plan {
        kind,
        subscription_model_ids,
    }
}

crate::native::inputs::checks! {
    Plan {
        kind_is_not_usage_window ["kind"] ne => "usage_window",
    }
    Policy {
        display_mode_is_not_persistent ["display_mode"] ne => "persistent",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_bar_keeps_nonzero_and_not_full_distinct() {
        assert_eq!(render_bar(0.001, 10), "[|         ]");
        assert_eq!(render_bar(0.999, 10), "[||||||||| ]");
        assert_eq!(format_percent_used(0.009), "<1%");
        assert_eq!(compact_duration(Some(90_000_000), 0), "1d 1h");
        assert_eq!(gauge_style(0.2), "yellow");
    }

    #[test]
    fn stale_windows_are_not_presented_as_current() {
        let snapshot = json!({"windows":[{"used_percent":15}]});
        let policy = json!({"show_unavailable":true});
        assert!(persistent_background_usage(&policy, &snapshot, false, false).is_none());
        assert_eq!(
            persistent_background_usage(&policy, &snapshot, true, true).unwrap()["unavailable"],
            true
        );
        assert_eq!(
            featured_first(&["x".into(), "y".into()], &["y".into(), "y".into()]),
            ["y", "x"]
        );
    }
}
