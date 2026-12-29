//! Resolve a config-set key before changing the user mapping. The caller
//! controls stdout/stderr and persists only successful decisions.
use serde_json::Value;

pub fn guard_section_overwrite(
    key: &str,
    value: &Value,
    user_config: &Value,
    force: bool,
) -> Result<String, String> {
    guard_with_notice(key, value, user_config, force, |_| {})
}

pub fn guard_with_notice(
    key: &str,
    value: &Value,
    user_config: &Value,
    force: bool,
    notice: impl FnOnce(&str),
) -> Result<String, String> {
    let existing = user_config.get(key).and_then(Value::as_object);
    let kind = match value {
        Value::Object(_) => "mapping",
        Value::Array(_) => "list",
        _ => "scalar",
    };
    if key == "model"
        && !force
        && (value.is_array() || (value.is_object() && existing.is_some()))
    {
        return Err(format!(
            "Cannot set 'model' to a {kind}. Use model.provider or model.default, \
             or use amateras config set --force model to replace the whole section."
        ));
    }
    let Some(section) = existing.filter(|_| !key.contains('.')) else {
        return Ok(key.into());
    };
    let count = section.len();
    if key == "model" {
        if force {
            notice(&format!(
                "Replacing entire 'model' section with a {kind} (discarding {count} sub-key(s))"
            ));
        } else {
            notice(&format!(
                "Redirecting 'model' to 'model.default' (preserving {count} sub-key(s))"
            ));
            return Ok("model.default".into());
        }
    }
    if force {
        return Ok(key.into());
    }
    let mut message =
        format!("Cannot replace '{key}', a configuration section with {count} sub-key(s).");
    if count > 0 {
        let keys: Vec<_> = section.keys().take(8).map(String::as_str).collect();
        message.push_str(&format!("\n  Sub-keys: {}", keys.join(", ")));
        if count > 8 {
            message.push_str(&format!("\n  ... and {} more", count - 8));
        }
    }
    // Never echo a potentially sensitive value in a terminal diagnostic.
    message.push_str(&format!(
        "\n  Use amateras config set {key}.<sub-key> <value> or \
         amateras config set --force {key} <value>."
    ));
    Err(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn model_shorthand_depends_on_existing_shape() {
        let cfg = json!({"model":{"provider":"custom"}});
        for value in [json!([]), json!({})] {
            assert!(guard_section_overwrite("model", &value, &cfg, false).is_err());
            assert_eq!(
                guard_section_overwrite("model", &value, &cfg, true).unwrap(),
                "model"
            );
        }
        let key = guard_with_notice("model", &json!("m"), &cfg, false, |msg| {
            assert!(msg.contains("preserving 1"));
        });
        assert_eq!(key.unwrap(), "model.default");
        assert!(guard_section_overwrite("model", &json!([]), &json!({}), false).is_err());
        assert_eq!(
            guard_section_overwrite("model", &json!({}), &json!({}), false).unwrap(),
            "model"
        );
    }

    #[test]
    fn refuse_section_loss_and_bound_diagnostics() {
        let mut cfg = json!({"x":{}, "x.y":{}});
        for i in 0..10 {
            cfg["x"][format!("k{i}")] = json!(i);
        }
        let val = json!("confidential");
        let err = guard_section_overwrite("x", &val, &cfg, false).unwrap_err();
        assert!(err.contains("and 2 more"));
        assert!(!err.contains("confidential"));
        assert_eq!(guard_section_overwrite("x", &val, &cfg, true).unwrap(), "x");
        assert_eq!(
            guard_section_overwrite("x.y", &val, &cfg, false).unwrap(),
            "x.y"
        );
    }
}
