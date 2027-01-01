//! Profile routing is explicit. Environment defaults are returned to the caller.
use serde_json::Value;
use std::collections::BTreeMap;
pub type Environment = BTreeMap<String, String>;
pub const STRICT: &str = "AMATERAS_MEDIA_DELIVERY_STRICT";
pub const TRUST_RECENT: &str = "AMATERAS_MEDIA_TRUST_RECENT_FILES";
pub const ALLOW_DIRS: &str = "AMATERAS_MEDIA_ALLOW_DIRS";
pub const TRUST_SECONDS: &str = "AMATERAS_MEDIA_TRUST_RECENT_SECONDS";

fn flag(raw: &str, default: bool) -> bool {
    match raw
        .trim()
        .trim_matches(['\'', '"'])
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" | "" => false,
        _ => default,
    }
}
fn scalar(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => value.to_string(),
    }
}
fn config_flag(gateway: &Value, key: &str) -> bool {
    if gateway[key].is_null() {
        return key == "trust_recent_files";
    }
    flag(&scalar(&gateway[key]), key == "strict")
}
fn directories(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(values) => values
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(if cfg!(windows) { ";" } else { ":" }),
        _ => String::new(),
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaPolicy {
    pub strict: bool,
    pub trust_recent_files: bool,
    pub allow_dirs: String,
    pub trust_recent_seconds: String,
}
impl MediaPolicy {
    /// A routed profile does not inherit the launching profile's environment.
    pub fn resolve(routed_config: Option<&Value>, env: &Environment) -> Self {
        if let Some(cfg) = routed_config {
            let g = &cfg["gateway"];
            return Self {
                strict: config_flag(g, "strict"),
                trust_recent_files: config_flag(g, "trust_recent_files"),
                allow_dirs: directories(&g["media_delivery_allow_dirs"]),
                trust_recent_seconds: scalar(&g["trust_recent_files_seconds"]),
            };
        }
        Self {
            strict: env.get(STRICT).is_some_and(|s| flag(s, false)),
            trust_recent_files: env.get(TRUST_RECENT).is_none_or(|s| flag(s, true)),
            allow_dirs: env.get(ALLOW_DIRS).cloned().unwrap_or_default(),
            trust_recent_seconds: env.get(TRUST_SECONDS).cloned().unwrap_or_default(),
        }
    }
    pub fn media_delivery_strict(&self) -> bool {
        self.strict
    }
    pub fn media_delivery_allow_dirs(&self) -> &str {
        &self.allow_dirs
    }
    pub fn media_delivery_trust_recent(&self) -> bool {
        self.trust_recent_files
    }
    pub fn media_delivery_trust_recent_seconds(&self) -> &str {
        &self.trust_recent_seconds
    }
}
pub fn apply_media_policy_env(config: &Value, routed: bool, env: &mut Environment) {
    let g = &config["gateway"];
    if routed || !g.is_object() {
        return;
    }
    for (key, name) in [("strict", STRICT), ("trust_recent_files", TRUST_RECENT)] {
        if !g[key].is_null() && env.get(name).is_none_or(String::is_empty) {
            env.insert(
                name.into(),
                if config_flag(g, key) {
                    "1".into()
                } else {
                    "0".into()
                },
            );
        }
    }
    let dirs = directories(&g["media_delivery_allow_dirs"]);
    if !dirs.is_empty() && env.get(ALLOW_DIRS).is_none_or(String::is_empty) {
        env.insert(ALLOW_DIRS.into(), dirs);
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        media_delivery_allow_dirs,
        trust_recent_files_seconds,
    }
    Config {
        gateway => {},
    }
    GatewayCfg {
        media_delivery_allow_dirs,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        media_delivery_allow_dirs,
        trust_recent_files_seconds,
    }
    Config {
        gateway => {},
    }
    GatewayCfg {
        media_delivery_allow_dirs,
    }
}
