//! Classic CLI settings, with no implicit changes to the host environment.
use super::{
    config_env_refs::EnvRefs,
    config_store::{merge_user_config, ConfigLayer, ConfigRead, ConfigStore, OnReadError},
};
use serde_json::{json, Value};
use std::{fs, path::Path};

pub fn resolve_prefill_messages_file(config: &Value, env: &EnvRefs<'_>) -> String {
    let override_path = env.lookup("AMATERAS_PREFILL_MESSAGES_FILE");
    let file = [
        override_path.as_deref(),
        config["prefill_messages_file"].as_str(),
        config["agent"]["prefill_messages_file"].as_str(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|path| !path.is_empty())
    .unwrap_or_default()
    .to_owned();
    file
}

pub fn load_prefill_messages(file: &str, profile: &Path, home: Option<&Path>) -> Vec<Value> {
    if file.is_empty() {
        return vec![];
    }
    let path = match file.strip_prefix("~/") {
        Some(relative) => match home {
            Some(home) => home.join(relative.trim_start_matches('/')),
            None => return vec![],
        },
        None => profile.join(file),
    };
    let Ok(text) = fs::read_to_string(path) else {
        return vec![];
    };
    serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default()
}

pub fn apply_cli_defaults(config: &mut Value, user: &Value) {
    if !config.is_object() {
        *config = json!({});
    }
    let mut model = match config.get("model") {
        Some(Value::String(name)) => json!({"default":name}),
        Some(value @ Value::Object(_)) => value.clone(),
        _ => json!({}),
    };
    for key in ["default", "base_url"] {
        if model.get(key).is_none() {
            model[key] = json!("");
        }
    }
    config["model"] = model;
    for (section, key, default) in [
        ("model", "provider", json!("auto")),
        ("display", "streaming", json!(true)),
        ("display", "cli_refresh_interval", json!(0)),
        ("openrouter", "min_coding_score", Value::Null),
        ("terminal", "lifetime_seconds", json!(300)),
    ] {
        if config[section].is_object() && user[section].get(key).is_none() {
            config[section][key] = default;
        }
    }
}

/// Derive both projections from a single snapshot, even during concurrent edits.
pub fn load_cli_config(
    store: &mut ConfigStore,
    defaults: &Value,
    managed: Option<&Value>,
    env: &EnvRefs<'_>,
    parse: impl Fn(&str) -> Result<Value, String>,
) -> Result<ConfigRead, String> {
    let mut read = store.read(
        ConfigLayer::Effective,
        OnReadError::Recover,
        defaults,
        managed,
        env,
        parse,
    )?;
    let mut config = merge_user_config(defaults, read.value.clone());
    apply_cli_defaults(&mut config, &read.value);
    read.value = config;
    Ok(read)
}

crate::hermes_cli::config::readers! {
    Config {
        agent => {},
        prefill_messages_file => "",
        browser => {},
        auxiliary => {},
        model,
    }
    AgentCfg {
        prefill_messages_file => "",
    }
    User {
        security_redact_secrets ["security", "redact_secrets"],
    }
}

pub const ORDERED_TERMINAL_DEFAULTS_BRIDGED: &[&str] = &[
    "cwd",
    "home_mode",
    "lifetime_seconds",
    "docker_image",
    "docker_forward_env",
    "modal_image",
    "daytona_image",
    "docker_volumes",
    "docker_mount_cwd_to_workspace",
    "docker_shared_container_key",
];

#[cfg(test)]
mod tests {
    use super::super::config_env_refs::Environment;
    use super::*;

    #[test]
    fn explicit_false_and_null_survive_cli_defaults() {
        let user =
            json!({"model":"chat","display":{"streaming":false,"cli_refresh_interval":null}});
        let mut value = merge_user_config(&json!({"terminal":{}}), user.clone());
        apply_cli_defaults(&mut value, &user);
        assert_eq!(value["display"], user["display"]);
        assert_eq!(
            value["model"],
            json!({"default":"chat","provider":"auto","base_url":""})
        );
        assert_eq!(value["terminal"]["lifetime_seconds"], 300);
    }

    #[test]
    fn local_profile_prefill_honors_override_and_bom() {
        let dir = std::env::temp_dir().join(format!("amateras-prefill-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("input.json"), "\u{feff}[{\"role\":\"user\"}]").unwrap();
        let vars = Environment::from([(
            "AMATERAS_PREFILL_MESSAGES_FILE".into(),
            " input.json ".into(),
        )]);
        let config = json!({"prefill_messages_file":"missing"});
        let file = resolve_prefill_messages_file(&config, &EnvRefs::refs_read_from(&vars));
        assert_eq!(
            load_prefill_messages(&file, &dir, None),
            vec![json!({"role":"user"})]
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
