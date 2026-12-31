//! Shared duration, time-window and selection rules for session archive/prune.
use crate::cron::jobs_time::{now_epoch, oneshot_instant, schedule_wall, utc_iso};
use serde_json::{json, Value};

pub fn parse_duration_seconds(value: &str) -> Option<f64> {
    let raw = super::input_sanitize::normalize_digits(
        value.trim_matches(super::input_sanitize::whitespace),
    )
    .to_ascii_lowercase();
    let split = raw
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(raw.len());
    let (number, suffix) = raw.split_at(split);
    if number.is_empty()
        || number.starts_with('.')
        || number.ends_with('.')
        || number.matches('.').count() > 1
    {
        return None;
    }
    let factor = match suffix.trim_start_matches(super::input_sanitize::whitespace) {
        "s" | "sec" | "secs" | "second" | "seconds" => 1.,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600.,
        "" | "d" | "day" | "days" => 86400.,
        "w" | "wk" | "wks" | "week" | "weeks" => 604800.,
        _ => return None,
    };
    let seconds = number.parse::<f64>().ok()? * factor;
    seconds.is_finite().then_some(seconds)
}
pub fn parse_point_in_time_at(value: &str, flag: &str, now: f64) -> Result<f64, String> {
    let s = value.trim_matches(super::input_sanitize::whitespace);
    if let Some(d) = parse_duration_seconds(s) {
        return Ok(now - d);
    }
    oneshot_instant(s,None).ok_or_else(||format!("Invalid value for {flag}: '{value}'. Use a duration like '5h', '30m', '2d', '1w', a bare number of days, or an ISO timestamp like '2026-07-05' or '2026-07-05 14:30'."))
}
pub fn parse_point_in_time(value: &str, flag: &str) -> Result<f64, String> {
    parse_point_in_time_at(value, flag, now_epoch())
}
pub fn format_epoch(ts: Option<f64>) -> String {
    ts.filter(|x| (0.0..=4_200_000_000.0).contains(x))
        .and_then(|t| schedule_wall(t.floor(), None))
        .and_then(|w| utc_iso(w).get(..16).map(|s| s.replace('T', " ")))
        .unwrap_or_else(|| "-".into())
}
const TIME_BOUNDS: &[(&str, &str, &str, &str)] = &[
    (
        "last_active_before",
        "older_than",
        "--older-than",
        "last active before {v}",
    ),
    (
        "last_active_after",
        "newer_than",
        "--newer-than",
        "last active after {v}",
    ),
    ("started_before", "before", "--before", "started before {v}"),
    ("started_after", "after", "--after", "started after {v}"),
];
const ARG_FILTERS: &[(&str, &str, &str)] = &[
    ("source", "source", "source '{v}'"),
    ("title_like", "title", "title contains '{v}'"),
    ("end_reason", "end_reason", "end reason '{v}'"),
    ("cwd_prefix", "cwd", "cwd under '{v}'"),
    ("min_messages", "min_messages", ">= {v} messages"),
    ("max_messages", "max_messages", "<= {v} messages"),
    ("model_like", "model", "model contains '{v}'"),
    ("provider", "provider", "provider '{v}'"),
    ("user_id", "user", "user '{v}'"),
    ("chat_id", "chat_id", "chat '{v}'"),
    ("chat_type", "chat_type", "chat type '{v}'"),
    ("branch_like", "branch", "git branch contains '{v}'"),
    ("min_tokens", "min_tokens", ">= {v} tokens"),
    ("max_tokens", "max_tokens", "<= {v} tokens"),
    ("min_tool_calls", "min_tool_calls", ">= {v} tool calls"),
    ("max_tool_calls", "max_tool_calls", "<= {v} tool calls"),
];
fn display(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
pub fn build_prune_filters_at(args: &Value, now: f64) -> Result<Value, String> {
    if !args.is_object() {
        return Err("Expected session filters".into());
    }
    if !args["min_cost"].is_null() || !args["max_cost"].is_null() {
        return Err("Cost filtering is unavailable".into());
    }
    let mut out = json!({"older_than_days":null});
    for &(key, attr, flag, _) in TIME_BOUNDS {
        out[key] = if args[attr].is_null() {
            Value::Null
        } else {
            json!(parse_point_in_time_at(&display(&args[attr]), flag, now)?)
        };
    }
    for (lo, hi, label, lo_flag, hi_flag) in [
        (
            "started_after",
            "started_before",
            "start-time",
            "--after",
            "--before",
        ),
        (
            "last_active_after",
            "last_active_before",
            "activity",
            "--newer-than",
            "--older-than",
        ),
    ] {
        if let (Some(a), Some(b)) = (out[lo].as_f64(), out[hi].as_f64()) {
            if a >= b {
                return Err(format!("Empty {label} window: the {lo_flag} bound ({}) is not earlier than the {hi_flag} bound ({}).",format_epoch(Some(a)),format_epoch(Some(b))));
            }
        }
    }
    for &(key, attr, _) in ARG_FILTERS {
        out[key] = args[attr].clone();
    }
    Ok(out)
}
pub fn build_prune_filters(args: &Value) -> Result<Value, String> {
    build_prune_filters_at(args, now_epoch())
}
pub fn describe_filters(filters: &Value) -> String {
    let mut parts = vec![];
    for &(key, _, _, template) in TIME_BOUNDS {
        let value = &filters[key];
        if !value.is_null() {
            let epoch = value
                .as_f64()
                .or_else(|| value.as_str()?.trim().parse().ok());
            parts.push(template.replace("{v}", &format_epoch(epoch)));
        }
    }
    for &(key, _, template) in ARG_FILTERS {
        let v = &filters[key];
        if !v.is_null()
            && (key.starts_with("min_")
                || key.starts_with("max_")
                || v.as_str().is_some_and(|s| !s.is_empty()))
        {
            parts.push(template.replace("{v}", &display(v)));
        }
    }
    if parts.is_empty() {
        "no filters (all ended sessions)".into()
    } else {
        parts.join(", ")
    }
}
crate::native::patterns::compiled!(
    DURATION_PATTERN,
    r#"\A(?:^(\d+(?:\.\d+)?)\s*(s|sec|secs|second|seconds|m|min|mins|minute|minutes|h|hr|hrs|hour|hours|d|day|days|w|wk|wks|week|weeks)$)"#
);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_accepts_separator_whitespace() {
        assert_eq!(parse_duration_seconds("２.５h"), Some(9000.));
        assert_eq!(
            parse_duration_seconds("\u{1c}2.5\u{1e}weeks\u{1f}"),
            Some(1512000.)
        );
    }

    #[test]
    fn duration_and_bounds() {
        assert_eq!(parse_duration_seconds("1.5 Hrs"), Some(5400.));
        assert_eq!(parse_duration_seconds("90"), Some(7776000.));
        for bad in [".1d", "-3", "1.s", "1e3", "1.2.3s"] {
            assert!(parse_duration_seconds(bad).is_none());
        }
        assert_eq!(
            parse_point_in_time_at("1970-01-01T01:00:00+01:00", "--before", 0.).unwrap(),
            0.
        );
        assert!(build_prune_filters_at(&json!({"after":"2d","before":"2d"}), 100.).is_err());
        let f = build_prune_filters_at(&json!({"min_messages":0,"source":"cli"}), 0.).unwrap();
        assert_eq!(describe_filters(&f), "source 'cli', >= 0 messages");
        assert_eq!(format_epoch(Some(f64::NAN)), "-");
    }
}
