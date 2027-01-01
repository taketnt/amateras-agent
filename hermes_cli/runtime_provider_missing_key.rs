//! Validate routed profile configuration before dispatch. Never query a
//! provider, forward a credential, or fall back to the server's environment.
use super::config_env_refs::{EnvRefs, Environment};
use serde_json::Value;
use std::path::Path;

pub const NO_KEY_PLACEHOLDER: &str = "no-key-required";

fn route(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

pub fn switch_probe_key<'a>(
    result: &'a Value,
    current_key: Option<&'a str>,
    current_base: Option<&str>,
) -> &'a str {
    if let Some(key) = result["api_key"].as_str().filter(|s| !s.is_empty()) {
        return key;
    }
    let new = result["base_url"].as_str().unwrap_or_default();
    if new.is_empty()
        || (!route(new).is_empty() && route(new) == route(current_base.unwrap_or_default()))
    {
        current_key.unwrap_or_default()
    } else {
        ""
    }
}

fn declared(entry: &Value) -> Option<&str> {
    ["key_env", "api_key_env"]
        .into_iter()
        .filter_map(|field| entry[field].as_str().map(str::trim))
        .find(|s| !s.is_empty())
}

fn owner<'a>(
    request: &str,
    runtime: &Value,
    model: &'a Value,
    config: &'a Value,
) -> Option<&'a str> {
    let url = route(runtime["base_url"].as_str().unwrap_or_default());
    let named = !matches!(request, "" | "custom" | "auto");
    let selected = named
        && runtime["source"]
            .as_str()
            .is_some_and(|s| s.starts_with("custom_provider:"));
    let providers = config["providers"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.iter())
        .map(|(name, entry)| (name.as_str(), entry));
    let custom = config["custom_providers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| (entry["name"].as_str().unwrap_or_default(), entry));
    for (name, entry) in providers.chain(custom) {
        if named && !request.eq_ignore_ascii_case(name) {
            continue;
        }
        if selected
            || (!url.is_empty() && entry["base_url"].as_str().is_some_and(|s| route(s) == url))
        {
            if let Some(key) = declared(entry) {
                return Some(key);
            }
            break;
        }
    }
    if !url.is_empty() && model["base_url"].as_str().is_some_and(|s| route(s) == url) {
        return declared(model);
    }
    None
}

/// Start with an empty lookup so server credentials cannot be interpolated
/// into the named profile. Return only entries from its own file.
pub fn routed_profile_values(home: &Path) -> Environment {
    super::dotenv_parser::load_dotenv_dict(&home.join(".env"), &Environment::new(), true)
        .into_iter()
        .map(|(k, v)| (super::config_env_refs::process_env_key(&k), v))
        .collect()
}

pub struct Profile<'a> {
    pub name: &'a str,
    pub home: &'a Path,
    pub routed: bool,
    pub values: &'a Environment,
}

#[derive(Debug, PartialEq, Eq)]
pub struct MissingKey {
    pub code: &'static str,
    pub provider: String,
    pub hint: String,
}

pub fn where_to_set_key(profile: &Profile<'_>, name: &str) -> String {
    let name = if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        name
    } else {
        "the declared key"
    };
    format!(
        "Set {name} in {} for profile '{}'.",
        profile.home.join(".env").display(),
        profile.name
    )
}

pub fn named_profile_key_hint(profile: &Profile<'_>, names: &[&str]) -> String {
    if matches!(profile.name, "" | "default") {
        return String::new();
    }
    names
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .map(|name| where_to_set_key(profile, name))
        .unwrap_or_default()
}

pub fn raise_if_declared_key_missing(
    requested: &str,
    runtime: &Value,
    model: &Value,
    config: &Value,
    explicit: Option<&str>,
    profile: &Profile<'_>,
) -> Result<(), MissingKey> {
    if !profile.routed
        || runtime["provider"] != "custom"
        || runtime["api_key"] != NO_KEY_PLACEHOLDER
        || explicit.is_some_and(|v| !v.trim().is_empty())
        || matches!(
            runtime["api_mode"].as_str(),
            Some("codex_app_server" | "bedrock_converse")
        )
    {
        return Ok(());
    }
    let request = requested.trim().to_ascii_lowercase();
    let Some(name) = owner(&request, runtime, model, config) else {
        return Ok(());
    };
    if EnvRefs::refs_read_from(profile.values)
        .lookup(name)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Ok(());
    }
    Err(MissingKey {
        code: "missing_api_key",
        provider: if request.is_empty() {
            "custom".into()
        } else {
            request
        },
        hint: where_to_set_key(profile, name),
    })
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        base_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        base_url || "",
    }
    Runtime {
        api_mode,
        base_url || "",
        provider,
        source || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        key_env,
    }
}

crate::native::inputs::checks! {
    Runtime {
        provider_is_not_custom ["provider"] ne => "custom",
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selected_owner_survives_explicit_endpoint_override() {
        let runtime = json!({"provider":"custom","source":"custom_provider:abc",
            "base_url":"https://new","api_key":NO_KEY_PLACEHOLDER});
        let config = json!({"providers":{"abc":{"base_url":"https://old","key_env":"ABC_KEY"}}});
        let values = Environment::new();
        let p = Profile {
            name: "dev",
            home: Path::new("profiles/dev"),
            routed: true,
            values: &values,
        };
        let check = |explicit| {
            raise_if_declared_key_missing("abc", &runtime, &Value::Null, &config, explicit, &p)
        };
        let err = check(None).unwrap_err();
        assert_eq!(err.code, "missing_api_key");
        assert!(err.hint.contains("ABC_KEY"));
        assert!(check(Some(NO_KEY_PLACEHOLDER)).is_ok());
    }

    #[test]
    fn never_reuse_keys_across_endpoints() {
        let new = json!({"base_url":"https://new"});
        assert_eq!(
            switch_probe_key(&new, Some("current"), Some("https://old")),
            ""
        );
        assert_eq!(
            switch_probe_key(&new, Some("current"), Some("https://new/")),
            "current"
        );
    }
}
