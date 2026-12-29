use serde_json::Value;

#[cfg(feature = "extended")]
#[path = "config_secret_display.patch.rs"]
mod patch;
#[cfg(feature = "extended")]
use patch::depth_limit;

#[cfg(not(feature = "extended"))]
fn depth_limit(value: &Value) -> Value {
    value.clone()
}

fn placeholder(text: &str) -> bool {
    let Some(name) = text.strip_prefix("${").and_then(|s| s.strip_suffix('}')) else {
        return false;
    };
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn redact_config_value(
    value: &Value,
    secret_key: &impl Fn(&str) -> bool,
    mask: &impl Fn(&str) -> String,
) -> Value {
    fn visit(
        v: &Value,
        depth: usize,
        secret: &impl Fn(&str) -> bool,
        mask: &impl Fn(&str) -> String,
    ) -> Value {
        if depth > 20 {
            return depth_limit(v);
        }
        match v {
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|i| visit(i, depth + 1, secret, mask))
                    .collect(),
            ),
            Value::Object(fields) => {
                let mut out = serde_json::Map::new();
                for (key, item) in fields {
                    let text = match item {
                        Value::Number(n) => n.to_string(),
                        Value::String(s) => s.clone(),
                        _ => String::new(),
                    };
                    let display = if secret(key) && !text.is_empty() && !placeholder(&text) {
                        Value::String(mask(&text))
                    } else {
                        visit(item, depth + 1, secret, mask)
                    };
                    out.insert(key.clone(), display);
                }
                Value::Object(out)
            }
            _ => v.clone(),
        }
    }
    visit(value, 0, secret_key, mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deeply_nested_values_follow_the_build_policy() {
        let mut value = json!({"pw":"private"});
        for _ in 0..21 {
            value = Value::Array(vec![value]);
        }
        let out = redact_config_value(&value, &|k| k == "pw", &|_| "***".into());
        #[cfg(feature = "extended")]
        assert!(!out.to_string().contains("private"));
        #[cfg(not(feature = "extended"))]
        assert_eq!(out, value);
    }

    #[test]
    fn masks_numbers_without_masking_flags_or_environment_references() {
        let v = json!([{"pw":42},{"pw":true},{"pw":"${ABC_2}"},{"pw":"${0}"}]);
        let out = redact_config_value(&v, &|k| k == "pw", &|_| "***".into());
        assert_eq!(
            out,
            json!([{"pw":"***"},{"pw":true},{"pw":"${ABC_2}"},{"pw":"***"}])
        );
        assert_eq!(v[0]["pw"], 42);
    }
}
