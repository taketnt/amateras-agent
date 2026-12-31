//! Local resolution of declared endpoints. Credentials never leave their owner.
use super::{credential_presence::entry_has_secret, provider_catalog::ProviderDescriptor};
use crate::providers::{base::hostname, ADOPTED_PROVIDERS};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Config,
    CommandRequired,
    InlinePresent,
    EnvironmentPresent,
}

#[derive(PartialEq, Eq)]
pub struct DeclaredProvider {
    pub provider: String,
    pub base_url: String,
    pub source: Source,
}

fn adopted(id: &str) -> bool {
    ADOPTED_PROVIDERS.contains(&id)
        || id.strip_prefix("custom:").is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        })
}

fn checked(url: &str) -> Option<&str> {
    let url = url.trim();
    let host = hostname(url)?;
    if url.contains(['@', '?', '#', '%', '\\'])
        || host == "nousresearch.com"
        || host.ends_with(".nousresearch.com")
        || !matches!(url.split_once("://")?.0, "http" | "https")
    {
        return None;
    }
    Some(url)
}

pub fn default_api_key_base_url<'a>(default: &'a str, env_url: &'a str) -> &'a str {
    if env_url.is_empty() {
        default
    } else {
        env_url.trim_end_matches('/')
    }
}

pub fn provider_env_base_url(
    descriptor: &ProviderDescriptor,
    local: impl FnOnce(&str) -> Option<String>,
) -> Option<String> {
    let name = &descriptor.base_url_env_var;
    if !adopted(&descriptor.slug) || !name.ends_with("_URL") {
        return None;
    }
    local(name)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// A bad override fails closed, without substituting a different route.
pub fn resolve_provider_base_url(
    provider: &str,
    default: &str,
    env_url: &str,
) -> Result<String, &'static str> {
    if !adopted(provider) {
        return Err("invalid_provider");
    }
    checked(default_api_key_base_url(default, env_url.trim()))
        .map(str::to_owned)
        .ok_or("invalid_endpoint")
}

fn enabled(entry: &Value) -> bool {
    match entry.get("enabled") {
        None => true,
        Some(Value::String(s)) => !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "false" | "no" | "off" | "0"
        ),
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        _ => false,
    }
}

/// All reads are profile-local. The callback reports presence only, and never
/// executes a command, resolves a secret or initiates a catalog probe.
pub fn resolve_declared_api_key_provider(
    provider: &str,
    config: &Value,
    present: impl FnOnce(&str, &str) -> bool,
) -> Result<DeclaredProvider, &'static str> {
    let provider = provider.trim();
    if !adopted(provider) {
        return Err("invalid_provider");
    }
    let rows = config["providers"].as_object().ok_or("invalid_provider")?;
    let entry = rows
        .get(provider)
        .filter(|v| v.is_object())
        .or_else(|| {
            rows.iter()
                .find(|(k, v)| k.trim() == provider && v.is_object())
                .map(|(_, v)| v)
        })
        .filter(|e| enabled(e))
        .ok_or("invalid_provider")?;
    let field = |k: &str| entry[k].as_str().map(str::trim).filter(|s| !s.is_empty());
    let url = field("base_url")
        .or_else(|| field("api"))
        .or_else(|| field("url"))
        .ok_or("invalid_provider")?;
    let base_url = checked(url)
        .ok_or("invalid_endpoint")?
        .trim_end_matches('/')
        .to_owned();
    let key = field("key_env").or_else(|| field("api_key_env"));
    let source = if field("key_cmd").is_some() {
        Source::CommandRequired
    } else if entry_has_secret(field("api_key"), None) {
        Source::InlinePresent
    } else if key.is_some_and(|k| {
        k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && present(provider, k)
    }) {
        Source::EnvironmentPresent
    } else {
        Source::Config
    };
    Ok(DeclaredProvider {
        provider: provider.to_owned(),
        base_url,
        source,
    })
}

crate::hermes_cli::config::readers! {
    Config {
        providers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn disabled_or_invalid_endpoint_does_not_consult_environment() {
        for entry in [
            json!({"enabled":"off","base_url":"https://example.org","key_env":"KEY"}),
            json!({"url":"https://user@example.org","key_env":"KEY"}),
        ] {
            let config = json!({"providers":{"custom":entry}});
            assert!(resolve_declared_api_key_provider("custom", &config, |_, _| panic!()).is_err());
        }
        assert!(resolve_provider_base_url("custom", "https://example.org", "bad").is_err());
    }

    #[test]
    fn explicit_local_source_precedence() {
        let mut cfg =
            json!({"providers":{"custom":{"api":"https://example.org/","key_env":"KEY"}}});
        let entry = resolve_declared_api_key_provider("custom", &cfg, |_, k| k == "KEY").unwrap();
        assert_eq!(entry.base_url, "https://example.org");
        assert_eq!(entry.source, Source::EnvironmentPresent);
        cfg["providers"]["custom"]["key_cmd"] = json!("unexecuted");
        let entry = resolve_declared_api_key_provider("custom", &cfg, |_, _| panic!()).unwrap();
        assert_eq!(entry.source, Source::CommandRequired);
    }
}
