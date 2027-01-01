//! Schema stamps must be read before defaults are applied.
use serde_json::Value;

pub fn coerce_config_version(value: &Value) -> u64 {
    match value {
        Value::Number(n) => n
            .as_u64()
            .unwrap_or_else(|| n.as_f64().unwrap_or_default() as u64),
        Value::String(s) => s.trim().parse().unwrap_or_default(),
        _ => 0,
    }
}

pub fn read_config_version_stamp(
    raw: Result<Option<&Value>, String>,
    latest: u64,
    strict: bool,
) -> Result<(Option<u64>, u64), String> {
    let latest = latest.max(1);
    let stamp = match raw {
        Err(e) if strict => return Err(e),
        Err(_) | Ok(None) => Some(latest),
        Ok(Some(doc)) if strict && !(doc.is_null() || doc.is_object()) => {
            return Err("config.yaml top-level value must be a mapping".into());
        }
        Ok(Some(doc)) => doc.get("_config_version").map(coerce_config_version),
    };
    Ok((stamp, latest))
}

pub fn check_config_version(
    raw: Result<Option<&Value>, String>,
    latest: u64,
    strict: bool,
) -> Result<(u64, u64), String> {
    read_config_version_stamp(raw, latest, strict).map(|(v, max)| (v.unwrap_or_default(), max))
}

pub fn lsp_reset_pending(config: &Value) -> bool {
    config
        .get("_config_version")
        .is_some_and(|stamp| coerce_config_version(stamp) < 60)
}

pub fn requires_lsp_migration(key: &str, value: &str) -> bool {
    match key {
        "lsp.enabled" => super::config_set_scalars::scalar_word(value) != Some(Value::Bool(false)),
        "lsp.install_strategy" => value != "manual",
        "lsp" => true,
        _ => false,
    }
}

crate::native::inputs::required! {
    OnDisk {
        lsp,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        config_version ["_config_version"],
    }
    Doc {
        config_version ["_config_version"],
    }
    OnDisk {
        config_version ["_config_version"],
    }
    ToWrite {
        config_version ["_config_version"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        config_version ["_config_version"],
    }
    ToWrite {
        lsp,
    }
}

crate::native::inputs::assign! {
    Config {
        set_config_version ["_config_version"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn absent_unstamped_invalid_and_future_are_distinct() {
        assert_eq!(
            read_config_version_stamp(Ok(None), 60, true),
            Ok((Some(60), 60))
        );
        for (doc, version) in [
            (json!({}), None),
            (json!({"_config_version":true}), Some(0)),
            (json!({"_config_version":-3}), Some(0)),
            (json!({"_config_version":" 71 "}), Some(71)),
        ] {
            assert_eq!(
                read_config_version_stamp(Ok(Some(&doc)), 60, true),
                Ok((version, 60))
            );
        }
        assert!(check_config_version(Err("bad".into()), 60, true).is_err());
        assert_eq!(
            check_config_version(Err("bad".into()), 60, false),
            Ok((60, 60))
        );
        assert!(check_config_version(Ok(Some(&json!([]))), 60, true).is_err());
    }

    #[test]
    fn legacy_lsp_opt_out_is_permitted() {
        assert!(lsp_reset_pending(&json!({"_config_version":59})));
        assert!(!lsp_reset_pending(&json!({})));
        assert!(!requires_lsp_migration("lsp.enabled", "off"));
        assert!(requires_lsp_migration("lsp.install_strategy", "auto"));
    }
}
