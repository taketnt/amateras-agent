//! Read platform settings from an explicit local config and caller-supplied fallback.
use serde_json::Value;
use std::collections::HashSet;

pub fn extra_or_env_flag(extra: &Value, key: &str, fallback: Option<&str>, strip: bool) -> bool {
    let flag = |s: &str| {
        let value = if strip { s.trim() } else { s };
        matches!(
            value.to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        )
    };
    match extra.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => flag(s),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => fallback.is_some_and(flag),
    }
}

pub fn extra_or_env_channel_set(
    extra: &Value,
    key: &str,
    fallback: Option<&str>,
    coerce_scalar: bool,
) -> HashSet<String> {
    let csv = |s: &str| {
        s.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    match extra.get(key) {
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.trim().to_owned()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) => csv(s),
        Some(Value::Number(n)) if coerce_scalar => HashSet::from([n.to_string()]),
        None | Some(Value::Null) => csv(fallback.unwrap_or_default()),
        _ => HashSet::new(),
    }
}
