//! Configuration parsing that preserves the caller's opt-out default.
use super::env::truthy_token;
use serde_json::Value;

pub const FALSY_STRINGS: &[&str] = &["0", "false", "no", "off"];

pub fn parse_bool_token(value: &str) -> Option<bool> {
    if truthy_token(value) {
        Some(true)
    } else if FALSY_STRINGS
        .iter()
        .any(|s| s.eq_ignore_ascii_case(value.trim()))
    {
        Some(false)
    } else {
        None
    }
}

/// Handle non-finite values before JSON conversion can turn them into null.
pub fn parse_bool_float(value: f64, default: bool) -> bool {
    if value.is_nan() {
        default
    } else {
        value != 0.0
    }
}

pub fn parse_bool(value: &Value, default: bool) -> bool {
    match value {
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().map_or(default, |x| parse_bool_float(x, default)),
        Value::String(s) => parse_bool_token(s).unwrap_or(default),
        _ => default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn unknown_inputs_keep_defaults() {
        for default in [false, true] {
            for value in [json!(null), json!("maybe"), json!([]), json!({"a":true})] {
                assert_eq!(parse_bool(&value, default), default);
            }
            assert_eq!(parse_bool_float(f64::NAN, default), default);
        }
        assert!(parse_bool_float(f64::INFINITY, false));
        assert!(parse_bool(&json!(-1), false));
        assert!(!parse_bool(&json!(-0.0), true));
        for s in [" 1 ", "TRUE", "YeS", "ON"] {
            assert_eq!(parse_bool_token(s), Some(true))
        }
        for s in ["0", "FALSE", "No ", "off"] {
            assert_eq!(parse_bool_token(s), Some(false))
        }
        assert_eq!(parse_bool_token("enabled"), None);
    }
}
