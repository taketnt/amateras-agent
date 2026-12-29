//! Scalar conversions for config set. Never round a decimal identifier to fit a float.
use serde_json::{Number, Value};

fn literal(value: &str) -> Option<String> {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'_'
            && (i == 0
                || !bytes[i - 1].is_ascii_digit()
                || !bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            return None;
        }
    }
    Some(value.replace('_', ""))
}

pub fn coerce_int(value: &str) -> Option<Number> {
    let value = literal(value)?;
    value
        .parse::<i64>()
        .map(Number::from)
        .or_else(|_| value.parse::<u64>().map(Number::from))
        .ok()
}

// Canonicalize a decimal as the nonzero digits and a power of ten. The sign
// does not change on parsing and both signed zeros compare equal.
fn decimal(value: &str) -> Option<(String, i64)> {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (base, power) = match unsigned.split_once(['e', 'E']) {
        Some((base, exponent)) => (base, exponent.parse::<i64>().ok()?),
        None => (unsigned, 0),
    };
    let (whole, fraction) = base.split_once('.').unwrap_or((base, ""));
    let digits = format!("{whole}{fraction}");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some((String::new(), 0));
    }
    let mantissa = significant.trim_end_matches('0');
    let exponent = power
        .checked_sub(fraction.len() as i64)?
        .checked_add((significant.len() - mantissa.len()) as i64)?;
    Some((mantissa.to_owned(), exponent))
}

pub fn coerce_float(value: &str) -> Option<f64> {
    let value = literal(value)?;
    let number: f64 = value.parse().ok()?;
    if number.is_finite() && decimal(&value)? == decimal(&number.to_string())? {
        Some(number)
    } else {
        None
    }
}

pub fn scalar_word(value: &str) -> Option<Value> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(Value::Bool(true)),
        "false" | "no" | "off" => Some(Value::Bool(false)),
        "null" | "none" | "~" => Some(Value::Null),
        _ => None,
    }
}

pub fn legacy_boolean_word(key: &str, value: &str) -> Option<bool> {
    if !matches!(
        key,
        "updates.pre_update_backup" | "compression.codex_responses_native"
    ) {
        return None;
    }
    match value.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub fn quoted_bool(stripped: &str) -> Option<bool> {
    let quote = stripped.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    scalar_word(stripped.strip_prefix(quote)?.strip_suffix(quote)?)?.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_and_safe_decimals() {
        assert_eq!(coerce_int(" +01_20 "), Some(Number::from(120)));
        assert_eq!(coerce_int("-0"), Some(Number::from(0)));
        assert_eq!(coerce_int("1.0"), None);
        assert_eq!(coerce_float(" 1.20_0e-2 "), Some(0.012));
        assert_eq!(coerce_float("-.0"), Some(0.0));
        assert_eq!(coerce_float("1e-7"), Some(0.0000001));
        for input in [
            "1__1",
            "_1",
            "1_",
            "1_.0",
            "NaN",
            "inf",
            "-Infinity",
            "1e999",
            "1e-999",
            "9007199254740993.0",
            "0.10000000000000001",
        ] {
            assert_eq!(coerce_float(input), None, "{input}");
        }
    }

    #[test]
    fn quoted_booleans_and_legacy_modes_are_distinct() {
        assert_eq!(scalar_word("none"), Some(Value::Null));
        assert_eq!(quoted_bool("' YES '"), Some(true));
        assert_eq!(quoted_bool("\"Off\""), Some(false));
        for input in ["'null'", "'1'", "'yes\"", "'", "true"] {
            assert_eq!(quoted_bool(input), None);
        }
        let key = "updates.pre_update_backup";
        assert_eq!(legacy_boolean_word(key, " FaLSe "), Some(false));
        assert_eq!(legacy_boolean_word(key, "off"), None);
        assert_eq!(legacy_boolean_word("other", "true"), None);
        assert_eq!(
            legacy_boolean_word("compression.codex_responses_native", "true"),
            Some(true)
        );
    }
}
