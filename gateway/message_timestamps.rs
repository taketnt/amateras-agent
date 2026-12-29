//! Render a timestamp once, keeping the stored message free of display prefixes.
use crate::{
    cron::jobs_time::{parse_iso, utc_iso},
    session_rules::timestamps::strip_leading_timestamp_prefixes,
};
use serde_json::Value;

/// Host-supplied zone rules can use distinct offsets at daylight-saving transitions.
pub trait TimeZone {
    fn local_to_epoch(&self, local_wall: f64) -> Option<f64>;
    fn offset_and_name(&self, epoch: f64) -> Option<(i32, String)>;
}
pub struct FixedZone<'a> {
    pub offset_seconds: i32,
    pub name: &'a str,
}
impl TimeZone for FixedZone<'_> {
    fn local_to_epoch(&self, local_wall: f64) -> Option<f64> {
        (self.offset_seconds.unsigned_abs() < 86400)
            .then_some(local_wall - self.offset_seconds as f64)
    }
    fn offset_and_name(&self, _epoch: f64) -> Option<(i32, String)> {
        (self.offset_seconds.unsigned_abs() < 86400)
            .then(|| (self.offset_seconds, self.name.into()))
    }
}
fn parse_time(text: &str, tz: Option<&dyn TimeZone>) -> Option<f64> {
    if let Some(epoch) = parse_iso(text) {
        return Some(epoch);
    }
    let naive = if matches!(text.len(), 8 | 10) && !text.contains(['T', ' ']) {
        format!("{text}T00:00:00Z")
    } else {
        format!("{text}Z")
    };
    let wall = parse_iso(&naive)?;
    match tz {
        Some(zone) => zone.local_to_epoch(wall),
        None => Some(wall),
    }
}
fn prefix<'a>(s: &'a str, tz: Option<&dyn TimeZone>) -> Option<(&'a str, Option<f64>)> {
    let (head, rest) = s.strip_prefix('[')?.split_once(']')?;
    if !strip_leading_timestamp_prefixes(&s[..head.len() + 2]).is_empty() {
        return None;
    }
    let epoch = if head.as_bytes().get(10) == Some(&b'T') {
        parse_time(head, tz)
    } else {
        head.get(4..23).and_then(|date| parse_time(date, tz))
    };
    Some((rest.trim_start(), epoch))
}
pub fn coerce_message_timestamp(v: &Value, tz: Option<&dyn TimeZone>) -> Option<f64> {
    if let Some(n) = v.as_f64() {
        return n.is_finite().then_some(n);
    }
    let s = v.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    prefix(s, tz)
        .and_then(|(_, e)| e)
        .or_else(|| s.parse::<f64>().ok())
        .or_else(|| parse_time(s, tz))
        .filter(|v| v.is_finite())
}
fn render(epoch: f64, tz: Option<&dyn TimeZone>) -> Option<String> {
    let (offset, name) = match tz {
        Some(z) => z.offset_and_name(epoch)?,
        None => (0, "UTC".to_string()),
    };
    if offset.unsigned_abs() >= 86400 || name.contains(['[', ']', '\r', '\n']) {
        return None;
    }
    let wall = (epoch + offset as f64).floor();
    let iso = utc_iso(wall);
    let date = iso.get(..10)?;
    let time = iso.get(11..19)?;
    let day = (wall as i64).div_euclid(86400).rem_euclid(7) as usize;
    let label = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day];
    let suffix = if name.is_empty() {
        String::new()
    } else {
        format!(" {name}")
    };
    Some(format!("[{label} {date} {time}{suffix}]"))
}
pub fn format_message_timestamp(v: &Value, tz: Option<&dyn TimeZone>) -> String {
    coerce_message_timestamp(v, tz)
        .and_then(|t| render(t, tz))
        .unwrap_or_default()
}
pub fn strip_leading_message_timestamps<'a>(
    content: &'a str,
    tz: Option<&dyn TimeZone>,
) -> (&'a str, Option<f64>) {
    let mut last = None;
    let mut text = content;
    while let Some((rest, epoch)) = prefix(text, tz) {
        text = rest;
        last = epoch.or(last);
    }
    (text, last)
}
pub fn render_user_content_with_timestamp(
    content: &str,
    v: &Value,
    tz: Option<&dyn TimeZone>,
) -> String {
    let (body, embedded) = strip_leading_message_timestamps(content, tz);
    let stamp = embedded
        .or_else(|| coerce_message_timestamp(v, tz))
        .and_then(|t| render(t, tz))
        .unwrap_or_default();
    if stamp.is_empty() {
        body.into()
    } else if body.is_empty() {
        stamp
    } else {
        format!("{stamp} {body}")
    }
}
