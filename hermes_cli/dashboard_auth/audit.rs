//! Bounded metadata only. Never log the original request or credentials.
use serde_json::{json, Value};
pub fn bounded_value(value: &Value) -> Value {
    match value {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(key, v)| {
                    let lower = key.to_ascii_lowercase();
                    let sensitive = [
                        "token",
                        "cookie",
                        "password",
                        "secret",
                        "authorization",
                        "credential",
                        "code",
                        "state",
                        "api_key",
                    ]
                    .iter()
                    .any(|name| lower.contains(name));
                    (
                        key.clone(),
                        if sensitive {
                            json!("[redacted]")
                        } else {
                            bounded_value(v)
                        },
                    )
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(bounded_value).collect()),
        Value::String(s) if s.chars().count() > 256 => json!(format!(
            "{}...[truncated]",
            s.chars().take(242).collect::<String>()
        )),
        _ => value.clone(),
    }
}
