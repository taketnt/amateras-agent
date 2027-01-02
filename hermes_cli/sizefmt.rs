use serde_json::Value;

fn parse_size(text: &str) -> Option<f64> {
    let text = super::input_sanitize::normalize_digits(
        text.trim_matches(super::input_sanitize::whitespace),
    );
    if !text.contains('_') {
        return text.parse().ok();
    }
    let bytes = text.as_bytes();
    for (i, _) in text.match_indices('_') {
        if i == 0
            || !bytes[i - 1].is_ascii_digit()
            || !bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
        {
            return None;
        }
    }
    text.replace('_', "").parse().ok()
}
pub fn format_bytes(n: &Value) -> String {
    let number = match n {
        Value::String(s) => parse_size(s),
        Value::Bool(v) => Some(if *v { 1.0 } else { 0.0 }),
        _ => n.as_f64(),
    };
    let Some(mut size) = number else {
        return "?".into();
    };
    // float() yields inf and nan; both fall through to the TB branch. `int(-inf)` raises
    // OverflowError upstream, which a display call site cannot surface, so it stays "?".
    if size.is_nan() {
        return "nan TB".into();
    }
    if size == f64::INFINITY {
        return "inf TB".into();
    }
    if size == f64::NEG_INFINITY {
        return "?".into();
    }
    if size < 1024.0 {
        return if size.abs() < 1.0 {
            "0 B".into()
        } else {
            format!("{:.0} B", size.trunc())
        };
    }
    for unit in ["KB", "MB", "GB"] {
        size /= 1024.0;
        if size < 1024.0 {
            return format!("{size:.1} {unit}");
        }
    }
    format!("{:.1} TB", size / 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numeric_strings_and_large_units() {
        assert_eq!(format_bytes(&json!("１_０２４")), "1.0 KB");
        assert_eq!(format_bytes(&json!("1_024")), "1.0 KB");
        assert_eq!(format_bytes(&json!("1__024")), "?");
        assert_eq!(format_bytes(&json!("-0.9")), "0 B");
        assert_eq!(format_bytes(&json!(1_u64 << 30)), "1.0 GB");
        assert_eq!(format_bytes(&json!(1_u64 << 40)), "1.0 TB");
    }

    #[test]
    fn units_and_fallbacks() {
        assert_eq!(format_bytes(&json!("1023.9")), "1023 B");
        assert_eq!(format_bytes(&json!(1024)), "1.0 KB");
        assert_eq!(format_bytes(&json!(1234567)), "1.2 MB");
        assert_eq!(format_bytes(&Value::Null), "?");
        assert_eq!(format_bytes(&json!("inf")), "inf TB");
        assert_eq!(format_bytes(&json!(" 1e400 ")), "inf TB");
        assert_eq!(format_bytes(&json!("nan")), "nan TB");
        assert_eq!(format_bytes(&json!("\u{1f}2048\u{1c}")), "2.0 KB");
        assert_eq!(format_bytes(&json!("-inf")), "?");
        assert_eq!(format_bytes(&json!(true)), "1 B");
        assert_eq!(format_bytes(&json!(-5)), "-5 B");
        assert_eq!(format_bytes(&json!([1])), "?");
    }
}
