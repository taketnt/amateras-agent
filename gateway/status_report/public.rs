use serde_json::{json, Map, Value};
pub(super) fn valid(s: &str, extra: &str) -> bool {
    s.len() <= 64
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}
pub(super) fn code(s: &str) -> bool {
    valid(s, "_") && s.as_bytes()[0].is_ascii_lowercase() && s == s.to_ascii_lowercase()
}
pub(super) fn platform(s: &str) -> bool {
    valid(s, "_-") && s == s.to_ascii_lowercase()
}
pub fn is_profile_platform_status_key(s: &str) -> bool {
    s.split_once(':')
        .is_some_and(|(p, k)| platform(p) && platform(k))
}
pub fn status_platform_key_allowed(key: &str, configured: Option<&[String]>) -> bool {
    if key.contains(':') {
        is_profile_platform_status_key(key)
    } else {
        configured.is_none_or(|keys| keys.iter().any(|s| s == key))
    }
}
pub fn strip_private_platform_entry_keys(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.remove("writer_pid");
        m.remove("writer_start_time");
    }
    v
}
pub fn merge_profile_gateway_platforms(
    out: &mut Map<String, Value>,
    profiles: &Value,
    active: &str,
) {
    for (p, items) in profiles.as_object().into_iter().flatten() {
        if p == active {
            continue;
        }
        for (k, v) in items.as_object().into_iter().flatten() {
            let key = format!("{p}:{k}");
            if v.is_object() && is_profile_platform_status_key(&key) {
                out.entry(key)
                    .or_insert_with(|| strip_private_platform_entry_keys(v.clone()));
            }
        }
    }
}
pub fn project_gateway_platforms(
    items: &Value,
    configured: Option<&[String]>,
    running: bool,
    state: &str,
) -> Value {
    Value::Object(
        items
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| {
                status_platform_key_allowed(k, configured)
                    && (running || (state == "startup_failed" && v["state"] == "fatal"))
            })
            .map(|(k, v)| (k.clone(), strip_private_platform_entry_keys(v.clone())))
            .collect(),
    )
}
pub fn public_platform_entry(v: &Value) -> Value {
    let mut r = json!({});
    if !v["state"].is_null() {
        r["state"] = match v["state"].as_str() {
            Some(
                "connected" | "connecting" | "disabled" | "disconnected" | "fatal" | "paused"
                | "retrying" | "running" | "ok",
            ) => v["state"].clone(),
            _ => json!("unknown"),
        };
    }
    if v["error_code"].as_str().is_some_and(code) {
        r["error_code"] = v["error_code"].clone()
    }
    if v["needs_attention"].is_boolean() {
        r["needs_attention"] = v["needs_attention"].clone()
    }
    for key in ["retrying_since", "updated_at"] {
        if let Some(s) = v[key].as_str() {
            if let Some(stamp) = normalize_stamp(s) {
                r[key] = Value::String(stamp);
            }
        }
    }
    r
}

/// Preserve the displayed offset and truncate fractions to microseconds like datetime.isoformat.
fn clock(raw: &str, offset: bool) -> Option<String> {
    let (base, fraction) = match raw.split_once(['.', ',']) {
        Some((base, frac)) if !frac.is_empty() && frac.bytes().all(|c| c.is_ascii_digit()) => {
            (base, frac.get(..6).unwrap_or(frac))
        }
        Some(_) => return None,
        None => (raw, ""),
    };
    let digits = base.replace(':', "");
    if !digits.bytes().all(|b| b.is_ascii_digit())
        || !matches!(digits.len(), 2 | 4 | 6)
        || (base.contains(':') && base.split(':').any(|v| v.len() != 2))
    {
        return None;
    }
    let padded = format!("{digits:0<6}");
    let (h, m, s) = (&padded[..2], &padded[2..4], &padded[4..]);
    if h > "23" || m > "59" || s > "59" {
        return None;
    }
    let mut out = format!("{h}:{m}");
    let micros = format!("{fraction:0<6}");
    if !offset || s != "00" || micros != "000000" {
        out.push_str(&format!(":{s}"));
        if micros != "000000" {
            out.push_str(&format!(".{micros}"));
        }
    }
    Some(out)
}

fn week_date(raw: &str) -> Option<(String, usize)> {
    use crate::cron::jobs_time::{parse_iso, utc_iso};
    let year = raw.get(..4)?;
    let hyphen = raw.get(4..6) == Some("-W");
    let n = if hyphen { 8 } else { 7 };
    let week = raw.get(n - 2..n)?.parse::<i64>().ok()?;
    let mut end = n;
    let tail = raw.get(n..)?;
    let weekday = if hyphen && tail.starts_with('-')
        || !hyphen && tail.as_bytes().first().is_some_and(u8::is_ascii_digit)
    {
        end += if hyphen { 2 } else { 1 };
        raw.get(end - 1..end)?.parse::<i64>().ok()?
    } else {
        1
    };
    if !(1..=53).contains(&week) || !(1..=7).contains(&weekday) {
        return None;
    }
    let jan4 = (parse_iso(&format!("{year}-01-04T00:00Z"))? / 86400.0) as i64;
    let monday = jan4 - (jan4 + 3).rem_euclid(7) + (week - 1) * 7;
    if !utc_iso(((monday + 3) * 86400) as f64).starts_with(year) {
        return None;
    }
    Some((
        utc_iso(((monday + weekday - 1) * 86400) as f64)
            .get(..10)?
            .into(),
        end,
    ))
}

fn normalize_stamp(raw: &str) -> Option<String> {
    use crate::cron::jobs_time::parse_iso;
    let raw = raw.trim();
    let (canonical, end) = if raw.get(4..6) == Some("-W") || raw.get(4..5) == Some("W") {
        week_date(raw)?
    } else {
        let end = if raw.get(4..5)? == "-" { 10 } else { 8 };
        let date = raw.get(..end)?;
        let canonical = if end == 8 {
            format!("{}-{}-{}", date.get(..4)?, date.get(4..6)?, date.get(6..8)?)
        } else {
            date.to_owned()
        };
        parse_iso(&format!("{canonical}T00:00:00Z"))?;
        (canonical, end)
    };
    let tail = raw.get(end..)?;
    let time = if tail.is_empty() {
        "00:00"
    } else {
        // ISO input permits a single Unicode separator before the clock.
        tail.get(tail.chars().next()?.len_utf8()..)?
    };
    let (time, zone) = if let Some(v) = time.strip_suffix(['Z', 'z']) {
        (v, "+00:00".to_owned())
    } else if let Some(i) = time.find(['+', '-']) {
        let offset = clock(&time[i + 1..], true)?;
        let sign = if offset == "00:00" {
            "+"
        } else {
            &time[i..i + 1]
        };
        (&time[..i], format!("{sign}{offset}"))
    } else {
        (time, "+00:00".to_owned())
    };
    Some(format!("{canonical}T{}{zone}", clock(time, false)?))
}

pub fn public_exit_reason(reason: &Value) -> Option<&str> {
    public_exit_reason_for_state(reason, None)
}
pub fn public_exit_reason_for_state<'a>(reason: &'a Value, state: Option<&str>) -> Option<&'a str> {
    if reason.is_null() {
        return None;
    }
    if let Some(s) = reason.as_str().filter(|s| code(s)) {
        return Some(s);
    }
    let s = reason.as_str().unwrap_or("").to_ascii_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|term| s.contains(*term));
    let startup = state.is_some_and(|v| v.eq_ignore_ascii_case("startup_failed"));
    Some(if !startup && has(&["signal", "sigterm", "sigint"]) {
        "signal"
    } else if state.is_some_and(|v| v.eq_ignore_ascii_case("stopped")) && has(&["shutdown", "stop"])
    {
        "planned_stop"
    } else if has(&["auth", "token", "unauthorized", "forbidden", "401", "403"]) {
        "auth_failed"
    } else if s.contains("rate") && s.contains("limit") {
        "rate_limited"
    } else if has(&["timeout", "timed out"]) {
        "timeout"
    } else if has(&[
        "network",
        "connection",
        "dns",
        "socket",
        "connect call failed",
        "failed to connect",
        "cannot connect",
        "unreachable",
        "name resolution",
    ]) {
        "network_error"
    } else if has(&["config", "missing", "invalid"]) {
        "invalid_config"
    } else if s.contains("startup") {
        "startup_failed"
    } else if s.contains("fatal") {
        "platform_fatal"
    } else if startup {
        "startup_failed"
    } else {
        "unknown"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespaced_keys_obey_both_segment_limits() {
        let max = "a".repeat(64);
        assert!(status_platform_key_allowed(
            &format!("{max}:{max}"),
            Some(&[])
        ));
        for k in ["A:b", "a:", "a:b:c", "a:-b", ":a", "a:é", "a:b\n"] {
            assert!(!status_platform_key_allowed(k, None));
        }
        assert!(!status_platform_key_allowed("slack", Some(&[])));
        assert!(!status_platform_key_allowed(&format!("{max}x:line"), None));
    }

    #[test]
    fn merge_keeps_primary_and_only_projects_startup_fatals_when_down() {
        let mut out =
            json!({"work:slack":{"state":"connected"},"line":{"state":"fatal","writer_pid":1}});
        merge_profile_gateway_platforms(
            out.as_object_mut().unwrap(),
            &json!({"default":{"teams":{}},"work":{"slack":{"state":"fatal"},
                "other:line":{},"teams":{"state":"fatal","writer_start_time":4}}}),
            "default",
        );
        assert_eq!(out["work:slack"]["state"], "connected");
        assert_eq!(out.as_object().unwrap().len(), 3);
        assert_eq!(
            project_gateway_platforms(&out, None, false, "stopped"),
            json!({})
        );
        assert_eq!(
            project_gateway_platforms(&out, None, false, "startup_failed"),
            json!({"line":{"state":"fatal"},"work:teams":{"state":"fatal"}})
        );
        assert_eq!(out["line"]["writer_pid"], 1);
    }

    #[test]
    fn public_fields_and_offsets_do_not_leak_private_values() {
        let raw = json!({"error_message":"private","state":"unexpected","error_code":"not safe",
            "needs_attention":1,"writer_pid":3,"updated_at":" 2024-02-29 13:45:01.1234567+0900 ",
            "retrying_since":"20250101T1011z"});
        assert_eq!(
            public_platform_entry(&raw),
            json!({"state":"unknown",
            "updated_at":"2024-02-29T13:45:01.123456+09:00","retrying_since":"2025-01-01T10:11:00+00:00"})
        );
        assert_eq!(
            normalize_stamp("2020-W53-7").as_deref(),
            Some("2021-01-03T00:00:00+00:00")
        );
        assert_eq!(normalize_stamp("2021-W53-1"), None);
        assert_eq!(normalize_stamp("2025-02-29"), None);
        assert_eq!(
            normalize_stamp("2024-02-29").as_deref(),
            Some("2024-02-29T00:00:00+00:00")
        );
        assert_eq!(
            public_platform_entry(&json!({"updated_at":123,"retrying_since":"bad"})),
            json!({})
        );
    }

    #[test]
    fn exit_classes_keep_codes_but_never_prose() {
        assert_eq!(public_exit_reason(&Value::Null), None);
        assert_eq!(public_exit_reason(&json!("custom_42")), Some("custom_42"));
        for (state, reason, class) in [
            ("stopped", "signal 9", "signal"),
            ("stopped", "requested shutdown", "planned_stop"),
            ("startup_failed", "signal 9", "startup_failed"),
            ("startup_failed", "config token missing", "auth_failed"),
            ("running", "DNS timeout", "timeout"),
            ("running", "server rate limit", "rate_limited"),
            ("running", "connection lost", "network_error"),
            ("running", "detail hidden", "unknown"),
        ] {
            assert_eq!(
                public_exit_reason_for_state(&json!(reason), Some(state)),
                Some(class)
            );
        }
    }
}

#[test]
fn public_iso_time_accepts_single_unicode_separator() {
    assert_eq!(
        normalize_stamp("2024-03-01日09:00:00Z").as_deref(),
        Some("2024-03-01T09:00:00+00:00")
    );
    assert_eq!(normalize_stamp("2024-03-01TT09:00:00Z"), None);
    assert_eq!(normalize_stamp("2024-03-01T25:00"), None);
}
