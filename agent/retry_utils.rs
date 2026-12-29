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
