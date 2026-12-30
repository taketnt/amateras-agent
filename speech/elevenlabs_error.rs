use serde_json::Value;
fn nonempty(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Array(a) => !a.is_empty(),
        _ => v.as_f64() != Some(0.0),
    }
}
fn display(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
pub fn elevenlabs_error_detail(body: &Value) -> String {
    let detail = if nonempty(&body["detail"]) {
        &body["detail"]
    } else {
        &body["error"]
    };
    if nonempty(&detail["message"]) {
        display(&detail["message"])
    } else if detail.is_object() || nonempty(detail) {
        display(detail)
    } else {
        String::new()
    }
}
pub fn elevenlabs_api_failure(
    label: &str,
    status: Option<u16>,
    body: &Value,
    fallback: &str,
) -> String {
    let Some(status) = status else {
        return fallback.into();
    };
    let mut msg = elevenlabs_error_detail(body);
    if msg.is_empty() {
        msg = if nonempty(body) {
            display(body)
        } else {
            fallback.into()
        };
    }
    format!("{label} error (HTTP {status}): {msg}")
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn error_fallbacks() {
        use serde_json::json;
        assert_eq!(
            elevenlabs_error_detail(&json!({"detail":"","error":{}})),
            "{}"
        );
        assert_eq!(
            elevenlabs_api_failure(
                "voice",
                Some(403),
                &json!({"detail":{"message":"refused"}}),
                "missing"
            ),
            "voice error (HTTP 403): refused"
        );
        assert_eq!(
            elevenlabs_api_failure("voice", None, &json!({"error":"ignored"}), "offline"),
            "offline"
        );
    }
}
