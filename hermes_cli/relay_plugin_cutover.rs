//! Shared migration guards for native NeMo Relay ownership.
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

pub const RELAY_PLUGINS_CONFIG_ENV: &str = "AMATERAS_NEMO_RELAY_PLUGINS_TOML";

pub const LEGACY_RELAY_PLUGIN_KEYS: [&str; 2] = ["nemo_relay", "observability/nemo_relay"];

pub const LEGACY_RELAY_EXPORT_ENV_VARS: [&str; 12] = [
    "AMATERAS_NEMO_RELAY_ATOF_ENABLED",
    "AMATERAS_NEMO_RELAY_ATOF_OUTPUT_DIRECTORY",
    "AMATERAS_NEMO_RELAY_ATOF_FILENAME",
    "AMATERAS_NEMO_RELAY_ATOF_MODE",
    "AMATERAS_NEMO_RELAY_ATIF_ENABLED",
    "AMATERAS_NEMO_RELAY_ATIF_OUTPUT_DIRECTORY",
    "AMATERAS_NEMO_RELAY_ATIF_FILENAME_TEMPLATE",
    "AMATERAS_NEMO_RELAY_ATIF_AGENT_NAME",
    "AMATERAS_NEMO_RELAY_ATIF_AGENT_VERSION",
    "AMATERAS_NEMO_RELAY_ATIF_EXPORT_TIMEOUT_S",
    "AMATERAS_NEMO_RELAY_ATIF_MODEL_NAME",
    "AMATERAS_NEMO_RELAY_ATIF_SUBAGENT_EXPORT_MODE",
];

/// Removed Relay plugin identities present in a config value (a list), sorted and unique.
pub fn legacy_relay_plugin_keys(values: &Value) -> Vec<String> {
    let Some(values) = values.as_array() else {
        return Vec::new();
    };
    values
        .iter()
        .filter_map(Value::as_str)
        .filter(|v| LEGACY_RELAY_PLUGIN_KEYS.contains(v))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Non-empty legacy Relay exporter variables in *env*, sorted.
pub fn configured_legacy_relay_env_vars(env: Option<&HashMap<String, String>>) -> Vec<String> {
    let Some(env) = env else {
        return Vec::new();
    };
    let mut names: Vec<String> = LEGACY_RELAY_EXPORT_ENV_VARS
        .iter()
        .filter(|name| {
            env.get(**name).is_some_and(|value| {
                !value
                    .trim_matches(crate::utils::text::whitespace)
                    .is_empty()
            })
        })
        .map(|name| (*name).to_owned())
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_keys_and_variables_are_reported_sorted() {
        let values = json!([
            "observability/nemo_relay",
            "x",
            1,
            "nemo_relay",
            "nemo_relay"
        ]);
        assert_eq!(
            legacy_relay_plugin_keys(&values),
            ["nemo_relay", "observability/nemo_relay"]
        );
        assert!(legacy_relay_plugin_keys(&json!("nemo_relay")).is_empty());
        let env: HashMap<String, String> = [
            ("AMATERAS_NEMO_RELAY_ATOF_MODE", "x"),
            ("AMATERAS_NEMO_RELAY_ATIF_ENABLED", "1"),
            ("AMATERAS_NEMO_RELAY_ATOF_FILENAME", "\u{1c} "),
            ("OTHER", "y"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into();
        assert_eq!(
            configured_legacy_relay_env_vars(Some(&env)),
            [
                "AMATERAS_NEMO_RELAY_ATIF_ENABLED",
                "AMATERAS_NEMO_RELAY_ATOF_MODE"
            ]
        );
        assert!(configured_legacy_relay_env_vars(None).is_empty());
    }
}
