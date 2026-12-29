use serde_json::Value;

pub fn format_bytes(n: &Value) -> String {
    let number = match n {
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(v) => Some(if *v { 1.0 } else { 0.0 }),
        _ => n.as_f64(),
    };
    let Some(mut size) = number.filter(|s| s.is_finite()) else {
        return "?".into();
    };
    if size < 1024.0 {
        return format!("{} B", size as i128);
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
    fn units_and_fallbacks() {
        assert_eq!(format_bytes(&json!("1023.9")), "1023 B");
        assert_eq!(format_bytes(&json!(1024)), "1.0 KB");
        assert_eq!(format_bytes(&json!(1234567)), "1.2 MB");
        assert_eq!(format_bytes(&Value::Null), "?");
    }
}
