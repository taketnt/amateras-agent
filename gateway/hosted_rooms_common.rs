//! Shared validation for hosted room records.
pub use crate::session_rules::hosted_rooms::{canonical_json, compact_json};
use serde_json::{Map, Value};

pub fn identifier<'a>(
    value: &'a Value,
    label: &str,
    max_chars: usize,
    check_shape: bool,
) -> Result<&'a str, String> {
    let s = value
        .as_str()
        .ok_or_else(|| format!("{label} must be a string"))?
        .trim();
    if s.is_empty()
        || s.chars().count() > max_chars
        || (check_shape
            && (!s.as_bytes()[0].is_ascii_alphanumeric()
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))))
    {
        return Err(format!("invalid {label}"));
    }
    Ok(s)
}
pub fn bounded_int<'a>(
    value: &Value,
    low: i64,
    high: Option<i64>,
    message: &'a str,
) -> Result<i64, &'a str> {
    value
        .as_i64()
        .filter(|&v| v >= low && high.is_none_or(|h| v <= h))
        .ok_or(message)
}
pub fn exact_fields<'a>(
    value: &'a Value,
    label: &str,
    required: &[&str],
    optional: &[&str],
) -> Result<&'a Map<String, Value>, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{label} must be an object"))?;
    let mut missing: Vec<_> = required
        .iter()
        .copied()
        .filter(|s| !obj.contains_key(*s))
        .collect();
    missing.sort_unstable();
    if !missing.is_empty() {
        return Err(format!("{label} is missing fields: {}", missing.join(", ")));
    }
    let mut unknown: Vec<_> = obj
        .keys()
        .map(String::as_str)
        .filter(|s| !required.contains(s) && !optional.contains(s))
        .collect();
    unknown.sort_unstable();
    if !unknown.is_empty() {
        return Err(format!(
            "{label} has unknown fields: {}",
            unknown.join(", ")
        ));
    }
    Ok(obj)
}
pub fn text<'a>(
    value: &'a Value,
    label: &str,
    max_bytes: usize,
    strip: bool,
) -> Result<&'a str, String> {
    let raw = value
        .as_str()
        .ok_or_else(|| format!("{label} must be a string"))?;
    if raw.trim().is_empty() {
        return Err(format!("{label} must not be empty"));
    }
    let s = if strip { raw.trim() } else { raw };
    if s.len() > max_bytes {
        return Err(format!("{label} is too large"));
    }
    Ok(s)
}
pub fn utf8_len(parts: &[&str]) -> usize {
    parts.iter().map(|x| x.len()).sum()
}
pub fn clock(now: Option<f64>) -> f64 {
    now.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
    })
}
