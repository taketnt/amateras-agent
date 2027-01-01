use serde_json::Value;
/// Parse an IMF-fixdate timestamp without consulting local time or the network.
pub fn http_date_timestamp(text: &str) -> Option<f64> {
    let input = text.split_once(',').map_or(text, |p| p.1);
    let mut fields = input.split_whitespace();
    let day = fields.next()?.parse::<i64>().ok()?;
    let name = fields.next()?;
    let month = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|m| m.eq_ignore_ascii_case(name))?;
    let year = fields.next()?.parse::<i64>().ok()?;
    if !(1..=9999).contains(&year) {
        return None;
    }
    let clock = fields
        .next()?
        .split(':')
        .map(str::parse::<i64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let &[hour, min, sec] = clock.as_slice() else {
        return None;
    };
    if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=59).contains(&sec) {
        return None;
    }
    if !matches!(fields.next(), None | Some("GMT" | "UTC" | "+0000")) || fields.next().is_some() {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day < 1 || day > days[month] {
        return None;
    }
    let prior = |y: i64| 365 * y + y / 4 - y / 100 + y / 400;
    let total = prior(year - 1) - prior(1969) + days[..month].iter().sum::<i64>() + day - 1;
    Some((total * 86400 + hour * 3600 + min * 60 + sec) as f64)
}
pub fn parse_retry_after_seconds(value: &Value, now: f64) -> Option<f64> {
    let v = if let Some(o) = value.as_object() {
        o.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))?
            .1
    } else {
        value
    };
    let delay = v
        .as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| Some(http_date_timestamp(v.as_str()?)? - now))?;
    delay.is_finite().then_some(delay.max(0.))
}
pub fn provider_retry_after_seconds(headers: &Value, body: &Value, now: f64) -> Option<f64> {
    [headers, &body["error"]["retry_after"], &body["retry_after"]]
        .into_iter()
        .filter_map(|v| parse_retry_after_seconds(v, now))
        .find(|s| *s > 0.)
}
/// The caller supplies a uniform sample in [0,1] from its own random source.
pub fn jittered_backoff(attempt: u32, base: f64, cap: f64, ratio: f64, sample: f64) -> f64 {
    let exponent = attempt.saturating_sub(1);
    let delay = if exponent >= 63 || base <= 0. {
        cap
    } else {
        (base * 2f64.powi(exponent as i32)).min(cap)
    };
    delay * (1. + ratio * sample.clamp(0., 1.))
}

use regex_lite::Regex;
use std::{borrow::Cow, sync::LazyLock};

pub const LIVE_RETRY_WAIT_CAP_S: f64 = 60.;
pub const RETRY_AFTER_CAP_S: f64 = 600.;
pub const ZAI_LONG_BACKOFF: [f64; 4] = [30., 60., 90., 120.];

pub fn status_of(error: &Value) -> Option<u16> {
    [
        &error["status_code"],
        &error["status"],
        &error["response"]["ResponseMetadata"]["HTTPStatusCode"],
        &error["response"]["status_code"],
    ]
    .into_iter()
    .find_map(http_status)
}

pub(crate) fn http_status(raw: &Value) -> Option<u16> {
    let n = raw.as_u64().or_else(|| raw.as_str()?.trim().parse().ok())?;
    (100..600).contains(&n).then_some(n as u16)
}

/// A wrapper with a body of its own is a separate HTTP response. Never
/// borrow the status from one response and the delay from another.
pub fn provider_error_source(error: &Value, explicit_only: bool) -> &Value {
    let mut current = error;
    for _ in 0..5 {
        if status_of(current).is_some()
            || !current["response"].is_null()
            || !current["body"].is_null()
        {
            return current;
        }
        let next = if !current["cause"].is_null() {
            &current["cause"]
        } else if explicit_only || current["suppress_context"] == true {
            break;
        } else {
            &current["context"]
        };
        if !next.is_object() {
            break;
        }
        current = next;
    }
    error
}

pub fn retry_error_source(error: &Value) -> &Value {
    let source = provider_error_source(error, true);
    if status_of(source) == Some(429) {
        source
    } else {
        error
    }
}

pub(crate) fn provider_body(error: &Value) -> &Value {
    if !error["body"].is_null() {
        &error["body"]
    } else if !error["response"]["body"].is_null() {
        &error["response"]["body"]
    } else {
        error
    }
}

pub(crate) fn provider_headers(error: &Value) -> &Value {
    if error["response"]["headers"].is_object() {
        &error["response"]["headers"]
    } else {
        &error["headers"]
    }
}

pub fn reset_envelope<'a>(error: &Value, body: &'a Value) -> Cow<'a, Value> {
    let keep = Cow::Borrowed(body);
    if !(body.is_string() || body.is_object())
        || status_of(error) != Some(429)
        || http_status(&error["response"]["status_code"]) != Some(429)
    {
        return keep;
    }
    let Some(content) = error["response"]["content"]
        .as_str()
        .filter(|s| s.len() <= 65536)
    else {
        return keep;
    };
    let Ok(mut envelope) = serde_json::from_str::<Value>(content) else {
        return keep;
    };
    if envelope["error"] != *body
        || !["retry_after", "resets_at", "reset_at", "resets_in_seconds"]
            .iter()
            .any(|k| !envelope[*k].is_null())
    {
        return keep;
    }
    if let Some(fields) = envelope.as_object_mut() {
        fields.retain(|k, _| {
            matches!(
                k.as_str(),
                "error" | "retry_after" | "resets_at" | "reset_at" | "resets_in_seconds"
            )
        });
    }
    Cow::Owned(envelope)
}

pub fn edge_error_page(error: &Value, now: f64) -> bool {
    let source = provider_error_source(error, false);
    let body = provider_body(source);
    let Some(code) = status_of(source) else {
        return false;
    };
    if !(500..600).contains(&code) || matches!(code, 503 | 529) || body["cloudflare_error"] != true
    {
        return false;
    }
    let header = parse_retry_after_seconds(provider_headers(source), now);
    header.is_none() || header == parse_retry_after_seconds(&body["retry_after"], now)
}

pub fn is_zai_coding_overload_error(
    base_url: &str,
    model: &str,
    status: Option<u16>,
    body: &Value,
) -> bool {
    if status != Some(429) || !model.to_ascii_lowercase().contains("glm-5.2") {
        return false;
    }
    let base = base_url.to_ascii_lowercase();
    let Some(path) = base.strip_prefix("https://api.z.ai/api/coding/paas/v4") else {
        return false;
    };
    if !path.is_empty() && !path.starts_with('/') {
        return false;
    }
    let code = &body["error"]["code"];
    [code, &body["code"]]
        .into_iter()
        .any(|c| c == 1305 || c == "1305")
        || [&body["message"], &body["error"]["message"], body]
            .into_iter()
            .filter_map(Value::as_str)
            .any(|msg| msg.to_ascii_lowercase().contains("temporarily overloaded"))
}

pub fn adaptive_rate_limit_backoff(attempt: u32, jitter: f64) -> Option<f64> {
    let index = attempt.checked_sub(4)? as usize;
    let base = ZAI_LONG_BACKOFF[index.min(ZAI_LONG_BACKOFF.len() - 1)];
    Some(jittered_backoff(1, base, base, 0.2, jitter))
}

pub fn format_reset_window(seconds: f64) -> String {
    let whole = seconds as u64;
    if whole >= 3600 {
        format!("~{}h", whole.div_ceil(3600))
    } else {
        format!("~{} min", whole.div_ceil(60))
    }
}

static QUOTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"quotaresetdelay[:\s"]+([0-9]+(?:\.[0-9]+)?)(ms|s)\b"#).unwrap());
static RETRY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"retry\s+(?:after\s+)?([0-9]+(?:\.[0-9]+)?)\s*(?:seconds|secs?|s)\b").unwrap()
});
static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"\bresets_in_seconds['"]?\s*[:=]\s*(['"]?)([0-9]+(?:\.[0-9]+)?)(['"]?)\s*(?:[,}\]]|$)"#,
    )
    .unwrap()
});
static INTRO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:resets?|try\s+again|retry|available(?:\s+again)?)\s+(?:in|after)\s+").unwrap()
});
static UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([0-9]+(?:\.[0-9]+)?)\s*(days?|d|hours?|hrs?|h|minutes?|mins?|milliseconds?|msecs?|ms|m|seconds?|secs?|s)").unwrap()
});

fn seconds(raw: &str) -> Option<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
}
fn duration(mut tail: &str) -> Option<f64> {
    let mut total = 0.;
    let mut previous = f64::INFINITY;
    for _ in 0..5 {
        let Some(c) = UNIT.captures(tail) else {
            break;
        };
        tail = &tail[c[0].len()..];
        if tail.starts_with(|c: char| c.is_ascii_alphabetic()) {
            break;
        }
        let scale = match &c[2] {
            "d" | "day" | "days" => 86400.,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.,
            _ => 0.001,
        };
        if scale >= previous {
            break;
        }
        total += seconds(&c[1])? * scale;
        previous = scale;
        tail = tail.trim_start().trim_start_matches(',').trim_start();
    }
    (previous.is_finite() && total.is_finite()).then_some(total)
}

/// Reset windows are for explanations. They never replace Retry-After.
pub fn reset_delay_from_message(message: &str) -> Option<f64> {
    let text = message.to_ascii_lowercase();
    for c in QUOTA.captures_iter(&text) {
        if let Some(n) = seconds(&c[1]) {
            return Some(if &c[2] == "ms" { n / 1000. } else { n });
        }
    }
    for c in RETRY.captures_iter(&text) {
        if let Some(n) = seconds(&c[1]) {
            return Some(n);
        }
    }
    for c in FIELD.captures_iter(&text) {
        if c[1] == c[3] {
            if let Some(n) = seconds(&c[2]) {
                return Some(n);
            }
        }
    }
    for m in INTRO.find_iter(&text) {
        if let Some(n) = duration(&text[m.end()..]) {
            return Some(n);
        }
    }
    None
}

// The clock is advisory. It must not become a sleep or change host policy.
// Match only zones whose offsets we can resolve without a host timezone DB.
static ISO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bresets?\s+(?:at\s+|on\s+)?([0-9]{4})-([0-9]{2})-([0-9]{2})[t ]([0-9]{1,2}):([0-9]{2})(?::([0-9]{2})(\.[0-9]+)?)?(z|[+-][0-9]{2}:?[0-9]{2})\b").unwrap()
});
static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bresets?\s+(?:at\s+|on\s+)?(?:([a-z]{3,9})\.?\s+([0-9]{1,2}),?\s+(?:at\s+)?)?([0-9]{1,2})(?::([0-9]{2}))?\s*(am|pm|a\.m\.|p\.m\.)?\s*(?:(?:\(([a-z_/]+)\))|(utc|gmt|z|jst)\b)?(?:\s*on\s+([a-z]{3,9})\.?\s+([0-9]{1,2})\b(?:\s*\(([a-z_/]+)\))?)?").unwrap()
});
static DELTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\(\s*in\s*~?\s*([0-9][^)]{0,64})\)").unwrap());

fn quota_context(prefix: &str) -> bool {
    let context = prefix
        .char_indices()
        .rev()
        .nth(89)
        .map_or(prefix, |(i, _)| &prefix[i..]);
    ["limit", "quota", "usage", "window"]
        .iter()
        .any(|s| context.contains(s))
}

fn calendar_time(month: &str, day: &str, second: f64, now: f64) -> Option<f64> {
    let name = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ]
    .into_iter()
    .find(|m| month == *m || month == &m[..3])?;
    // A nearby date can cross a year boundary. Select by distance, without
    // silently advancing an invalid or recently expired date by a full year.
    let approximate = (1970. + now / 31556952.).floor() as i32;
    (approximate - 1..=approximate + 1)
        .filter_map(|year| {
            let midnight =
                http_date_timestamp(&format!("{day} {} {year} 00:00:00 GMT", &name[..3]))?;
            Some(midnight + second)
        })
        .min_by(|a, b| (a - now).abs().total_cmp(&(b - now).abs()))
}

pub fn reset_instant_from_message(message: &str, now: f64) -> Option<f64> {
    if !(0.0..253402300800.).contains(&now) {
        return None;
    }
    let text = message.to_ascii_lowercase();
    let nearby = |t: f64| t > now - 86400. && t <= now + 14. * 86400.;
    for c in ISO.captures_iter(&text) {
        if !quota_context(&text[..c.get(0)?.start()]) {
            continue;
        }
        let Some(month) = c[2]
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| {
                [
                    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
                    "Dec",
                ]
                .get(i)
                .copied()
            })
        else {
            continue;
        };
        let zone = &c[8];
        let offset = if zone == "z" {
            0.
        } else {
            let hh = seconds(&zone[1..3])?;
            let mm = seconds(&zone[zone.len() - 2..])?;
            if hh > 23. || mm > 59. {
                continue;
            }
            (hh * 3600. + mm * 60.) * if zone.starts_with('-') { -1. } else { 1. }
        };
        let stamp = format!(
            "{} {} {} {}:{}:{} GMT",
            &c[3],
            month,
            &c[1],
            &c[4],
            &c[5],
            c.get(6).map_or("00", |v| v.as_str())
        );
        if let Some(t) = http_date_timestamp(&stamp) {
            let fraction = c
                .get(7)
                .and_then(|v| seconds(v.as_str()))
                .unwrap_or_default();
            let instant = t + fraction - offset;
            if nearby(instant) {
                return Some(instant);
            }
        }
    }
    for c in CLOCK.captures_iter(&text) {
        let hit = c.get(0)?;
        if !quota_context(&text[..hit.start()]) {
            continue;
        }
        let tail = text[hit.end()..].trim_start();
        if tail.starts_with("on ")
            || tail.starts_with('+')
            || tail.starts_with('-')
            || tail.starts_with(':')
        {
            continue;
        }
        let mut h = seconds(&c[3])?;
        let minute = c.get(4).and_then(|v| seconds(v.as_str()));
        if let Some(ampm) = c.get(5) {
            if !(1.0..=12.0).contains(&h) {
                continue;
            }
            h = h % 12.
                + if ampm.as_str().starts_with('p') {
                    12.
                } else {
                    0.
                };
        } else if minute.is_none() {
            continue;
        }
        let m = minute.unwrap_or_default();
        if h > 23. || m > 59. {
            continue;
        }
        if c.get(1).is_some() && c.get(8).is_some() {
            continue;
        }
        let dated = c.get(1).zip(c.get(2)).or_else(|| c.get(8).zip(c.get(9)));
        if dated.is_none() {
            if let Some(delta) = DELTA.captures(tail).and_then(|v| duration(&v[1])) {
                if nearby(now + delta) {
                    return Some(now + delta);
                }
                continue;
            }
        }
        let zone = c.get(6).or_else(|| c.get(7)).or_else(|| c.get(10));
        if c.get(6).or_else(|| c.get(7)).is_some() && c.get(10).is_some() {
            continue;
        }
        let offset = match zone.map(|z| z.as_str()) {
            Some("utc" | "gmt" | "z" | "etc/utc" | "etc/gmt") => 0.,
            Some("asia/tokyo" | "jst") => 32400.,
            _ => continue,
        };
        let second = h * 3600. + m * 60.;
        let local = now + offset;
        if let Some((month, day)) = dated {
            if let Some(t) = calendar_time(month.as_str(), day.as_str(), second, local)
                .map(|t| t - offset)
                .filter(|t| nearby(*t))
            {
                return Some(t);
            }
        } else {
            let delay = second - local.rem_euclid(86400.);
            return Some(now + if delay <= 0. { delay + 86400. } else { delay });
        }
    }
    None
}

crate::native::patterns::compiled!(
    LIMIT_CONTEXT_PATTERN,
    r#"(?i)rate[\s_-]?limit|limit|quota|usage|window"#
);

crate::native::patterns::compiled!(
    TRAILING_ON_DATE_PATTERN,
    r#"(?i)\A(?:\s+on\s+(?:[A-Za-z]{3,9}\.?\s+\d{1,2}|\d{4}-\d{2}-\d{2})\b)"#
);

crate::native::inputs::fields! {
    Body {
        cloudflare_error,
        error,
        retry_after,
    }
    Response {
        response_metadata ["ResponseMetadata"],
    }
}

pub const ZAI_CODING_OVERLOAD_SHORT_ATTEMPTS: usize = 3;
pub const MAX_RESET_HORIZON_SECONDS: f64 = 14.0 * 86400.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        error,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Meta {
        httpstatus_code ["HTTPStatusCode"],
    }
}

crate::native::inputs::checks! {
    Body {
        cloudflare_error_is_true ["cloudflare_error"] eq => true,
    }
}

#[cfg(test)]
mod provider_timing_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn status_locations_and_bounds() {
        for (raw, n) in [
            (json!(99), None),
            (json!(100), Some(100)),
            (json!(" 429 "), Some(429)),
            (json!(599), Some(599)),
            (json!(600), None),
            (json!(-1), None),
            (json!(429.5), None),
            (json!(true), None),
            (json!("failed"), None),
        ] {
            for e in [
                json!({"status_code":raw}),
                json!({"status":raw}),
                json!({"response":{"status_code":raw}}),
                json!({"response":{"ResponseMetadata":{"HTTPStatusCode":raw}}}),
            ] {
                assert_eq!(status_of(&e), n, "{e}")
            }
        }
        assert_eq!(
            status_of(&json!({"status_code":403,"response":{"status_code":429}})),
            Some(403)
        );
    }
    #[test]
    fn wrappers_respect_http_boundaries() {
        let limit = json!({"status_code":429,"retry_after":123});
        let mut chain = limit.clone();
        for depth in 1..=6 {
            chain = json!({"cause":chain});
            let expected = if depth < 5 { &limit } else { &chain };
            assert_eq!(provider_error_source(&chain, false), expected);
            assert_eq!(retry_error_source(&chain), expected);
        }
        for mut outer in [
            json!({"status":400}),
            json!({"body":{}}),
            json!({"response":{}}),
        ] {
            outer["cause"] = limit.clone();
            assert_eq!(provider_error_source(&outer, false), &outer);
            assert_eq!(retry_error_source(&outer), &outer);
        }
        let c = json!({"context":limit});
        assert_eq!(provider_error_source(&c, false), &limit);
        assert_eq!(retry_error_source(&c), &c);
        let c = json!({"context":limit,"suppress_context":true});
        assert_eq!(provider_error_source(&c, false), &c);
        let c = json!({"cause":{"status_code":503},"context":limit});
        assert_eq!(status_of(provider_error_source(&c, false)), Some(503));
        assert_eq!(retry_error_source(&c), &c);
    }
    #[test]
    fn siblings_require_matching_error_and_status() {
        for body in [json!("slow down"), json!({"code":"rate_limit"})] {
            for field in ["retry_after", "resets_in_seconds", "reset_at", "resets_at"] {
                let content = json!({"error":body,field:45,"ignored":"private"}).to_string();
                let mut err =
                    json!({"status_code":429,"response":{"status_code":"429","content":content}});
                let envelope = reset_envelope(&err, &body);
                assert_eq!(envelope[field], 45);
                assert_eq!(envelope["error"], body);
                assert!(envelope.get("ignored").is_none());
                assert_eq!(reset_envelope(&err, &json!("other")).as_ref(), "other");
                err["response"]["status_code"] = json!(503);
                assert!(matches!(reset_envelope(&err, &body), Cow::Borrowed(_)));
            }
        }
    }
    #[test]
    fn bad_envelopes_remain_untouched() {
        let body = json!("x");
        for content in [
            "{".into(),
            json!({"error":"x","extra":1}).to_string(),
            json!({"error":"x","retry_after":1,"padding":"x".repeat(65536)}).to_string(),
        ] {
            let err = json!({"response":{"status_code":429,"content":content}});
            assert!(matches!(reset_envelope(&err, &body), Cow::Borrowed(_)));
        }
    }
    #[test]
    fn retry_delay_precedence_and_date() {
        let body = json!({"retry_after":10,"error":{"retry_after":5}});
        for (h, n) in [
            (json!("1.25"), 1.25),
            (json!(2), 2.),
            (json!("Thu, 01 Jan 1970 00:00:15 GMT"), 12.),
            (json!(0), 5.),
            (json!("NaN"), 5.),
            (json!("Thu, 29 Feb 1900 00:00:00 GMT"), 5.),
        ] {
            assert_eq!(
                provider_retry_after_seconds(&json!({"rEtRy-aFteR":h}), &body, 3.),
                Some(n)
            );
        }
        assert_eq!(
            provider_retry_after_seconds(&Value::Null, &json!({"retry_after":10}), 0.),
            Some(10.)
        );
    }
    #[test]
    fn edge_fast_path_only_for_identified_pages() {
        for code in [400, 429, 500, 502, 503, 504, 524, 529] {
            let mut e =
                json!({"status_code":code,"body":{"cloudflare_error":true,"retry_after":30}});
            let expected = matches!(code, 500 | 502 | 504 | 524);
            assert_eq!(edge_error_page(&e, 0.), expected);
            e["headers"] = json!({"Retry-After":30});
            assert_eq!(edge_error_page(&e, 0.), expected);
            e["headers"] = json!({"Retry-After":45});
            assert!(!edge_error_page(&e, 0.));
            e["body"] = json!({"message":"Cloudflare"});
            assert!(!edge_error_page(&e, 0.));
        }
    }
    #[test]
    fn coding_endpoint_evidence_is_conjunctive() {
        let url = "https://api.z.ai/api/coding/paas/v4";
        for body in [
            json!({"code":1305}),
            json!({"error":{"code":"1305"}}),
            json!("temporarily overloaded"),
            json!({"message":"Temporarily overloaded"}),
        ] {
            for endpoint in [url, &format!("{url}/chat/completions")] {
                assert!(is_zai_coding_overload_error(
                    endpoint,
                    "GLM-5.2",
                    Some(429),
                    &body
                ));
                assert!(!is_zai_coding_overload_error(
                    endpoint,
                    "glm-5.1",
                    Some(429),
                    &body
                ));
                assert!(!is_zai_coding_overload_error(
                    endpoint,
                    "glm-5.2",
                    Some(503),
                    &body
                ));
            }
            for endpoint in [
                "http://api.z.ai/api/coding/paas/v4",
                "https://api.z.ai/api/paas/v4",
                "https://api.z.ai.example/api/coding/paas/v4",
                &format!("{url}0"),
            ] {
                assert!(!is_zai_coding_overload_error(
                    endpoint,
                    "glm-5.2",
                    Some(429),
                    &body
                ));
            }
        }
        assert!(!is_zai_coding_overload_error(
            url,
            "glm-5.2",
            Some(429),
            &json!({"code":1306})
        ));
    }
    #[test]
    fn long_backoff_has_bounded_jitter() {
        for n in 0..4 {
            assert_eq!(adaptive_rate_limit_backoff(n, 0.), None)
        }
        for (n, base) in [
            (4, 30.),
            (5, 60.),
            (6, 90.),
            (7, 120.),
            (8, 120.),
            (u32::MAX, 120.),
        ] {
            assert_eq!(adaptive_rate_limit_backoff(n, -1.), Some(base));
            assert_eq!(adaptive_rate_limit_backoff(n, 2.), Some(base * 1.2));
        }
    }
    #[test]
    fn relative_reset_grammars() {
        for (msg, n) in [
            ("quotaResetDelay: 123ms", 0.123),
            ("\"quotaResetDelay\":\"7.5s\"", 7.5),
            ("retry 5s", 5.),
            ("retry after 12 seconds", 12.),
            ("resets_in_seconds=45", 45.),
            ("{'resets_in_seconds':'1.25'}", 1.25),
            ("resets in 1d2h3m4s500ms", 93784.5),
            ("available again in 1 day, 2 hours, 30 minutes", 95400.),
            ("try again in a moment; resets in 3hrs", 10800.),
            ("reset after 12.5 minutes", 750.),
            ("resets in 100 milliseconds", 0.1),
            ("retry in 1h 45m", 6300.),
        ] {
            assert_eq!(reset_delay_from_message(msg), Some(n), "{msg}");
        }
    }
    #[test]
    fn arbitrary_numbers_are_not_delays() {
        for msg in [
            "reset in 9 requests",
            "reset in 2 months",
            "resets in -4s",
            "resets in 1hourly",
            "retry 300",
            "reset_in_seconds:123",
            "resets_in_seconds:'3\"",
            "resets in NaNs",
            "resets_in_seconds:42e2",
            "quotaResetDelay: 123minutes",
            "resets at 10:20 UTC",
        ] {
            assert_eq!(reset_delay_from_message(msg), None, "{msg}");
        }
    }
    #[test]
    fn absolute_offsets_and_wall_clocks() {
        for (text, t) in [
            ("quota resets at 1970-01-01T00:01:30.5Z", 90.5),
            ("usage resets 1970-01-01T09:01+0900", 60.),
            ("window resets on 1970-01-01 00:01-01:00", 3660.),
            ("limit resets at 01:00 UTC", 3600.),
            ("limit resets 12pm (GMT)", 43200.),
            ("limit resets 12am (UTC)", 86400.),
            ("quota resets 3pm (Asia/Tokyo)", 21600.),
            ("quota resets January 2, 3pm (Asia/Tokyo)", 108000.),
            ("quota resets 3pm (Asia/Tokyo) on Jan 2", 108000.),
            ("quota resets 3pm on Jan 2 (Asia/Tokyo)", 108000.),
            ("limit resets at 09:31 (in 1h 38m)", 5880.),
            ("limit resets at 09:31 (in ~38m)", 2280.),
        ] {
            assert_eq!(reset_instant_from_message(text, 0.), Some(t), "{text}");
        }
    }
    #[test]
    fn clock_safety() {
        for msg in [
            "resets 3pm (UTC)",
            "quota resets 5 times",
            "limit resets 3:00",
            "quota resets at 25:00 UTC",
            "quota resets 0am UTC",
            "limit resets at 03:60 GMT",
            "quota resets at 03:00 (unknown)",
            "limit resets Jan 34, 3pm UTC",
            "limit resets Feb 29, 3pm UTC",
            "quota resets 1970-01-16T00:00Z",
            "quota resets 1970-02-30T00:00Z",
            "limit resets 3pm (UTC) on 1970-01-01",
            "limit resets 3pm (UTC) on Dec 13",
            "quota resets 1970-01-02T00:00+24:00",
        ] {
            assert_eq!(reset_instant_from_message(msg, 0.), None, "{msg}");
        }
        assert_eq!(
            reset_instant_from_message("usage resets 3pm UTC", f64::NAN),
            None
        );
        assert_eq!(
            reset_instant_from_message(&format!("quota {} resets 3pm UTC", "日".repeat(91)), 0.),
            None
        );
    }
    #[test]
    fn calendar_boundary() {
        let now = http_date_timestamp("31 Dec 2023 23:59:00 GMT").unwrap();
        assert_eq!(
            reset_instant_from_message("limit resets Jan 1, 12am UTC", now),
            Some(now + 60.)
        );
        let now = http_date_timestamp("28 Feb 2024 23:59:00 GMT").unwrap();
        assert_eq!(
            reset_instant_from_message("limit resets Feb 29, 12am UTC", now),
            Some(now + 60.)
        );
    }
}
