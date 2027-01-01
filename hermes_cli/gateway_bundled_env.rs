//! Resource directories inherited by a supervised gateway.
use std::collections::BTreeMap;

pub const BUNDLED_RESOURCE_ENV_VARS: [&str; 5] = [
    "AMATERAS_BUNDLED_PLUGINS",
    "AMATERAS_BUNDLED_SKILLS",
    "AMATERAS_BUNDLED_LOCALES",
    "AMATERAS_OPTIONAL_SKILLS",
    "AMATERAS_TUI_DIR",
];

pub fn bundled_resource_env_pairs(
    live: impl Fn(&str) -> Option<String>,
    prior: &BTreeMap<String, String>,
) -> Vec<(&'static str, String)> {
    let mut pairs = Vec::new();
    for name in BUNDLED_RESOURCE_ENV_VARS {
        let current = live(name).unwrap_or_default();
        let value = if current.trim().is_empty() {
            prior.get(name).map_or("", |v| v.trim())
        } else {
            current.trim()
        };
        if !value.is_empty() && !value.contains(['\n', '\r', '\0']) {
            pairs.push((name, value.to_owned()));
        }
    }
    pairs
}

pub fn systemd_env_line(name: &str, value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("Environment=\"{name}={escaped}\"\n")
}

pub fn systemd_bundled_env_block(pairs: &[(&str, String)]) -> String {
    pairs.iter().map(|(k, v)| systemd_env_line(k, v)).collect()
}

#[allow(clippy::format_collect)]
pub fn launchd_bundled_env_xml(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(name, v)| {
            let escaped = v
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            format!("\n        <key>{name}</key>\n        <string>{escaped}</string>")
        })
        .collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        environment_variables ["EnvironmentVariables"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_wins_and_the_unit_supplies_missing_paths() {
        let prior = BTreeMap::from([
            ("AMATERAS_BUNDLED_PLUGINS".into(), "old".into()),
            ("AMATERAS_TUI_DIR".into(), " /local/ui ".into()),
        ]);
        let pairs = bundled_resource_env_pairs(
            |name| name.ends_with("PLUGINS").then(|| "/x&y/%".into()),
            &prior,
        );
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[1].1, "/local/ui");
        assert!(systemd_bundled_env_block(&pairs).contains("/x&y/%%"));
        assert!(launchd_bundled_env_xml(&pairs).contains("/x&amp;y/%"));
    }
}
