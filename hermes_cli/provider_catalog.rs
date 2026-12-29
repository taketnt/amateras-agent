//! Provider metadata shared by selection surfaces. Never reads credential values.
use crate::providers::{Registry, ADOPTED_PROVIDERS};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDescriptor {
    pub slug: String,
    pub label: String,
    pub description: String,
    pub auth_type: String,
    pub tab: &'static str,
    pub api_key_env_vars: Vec<String>,
    pub base_url_env_var: String,
    pub signup_url: String,
    pub order: usize,
}

pub fn tab_for_auth_type(auth: &str) -> &'static str {
    match auth {
        "oauth_device_code" | "oauth_external" | "external_process" => "accounts",
        _ => "keys",
    }
}

fn text<'a>(obj: &'a Value, key: &str) -> Option<&'a str> {
    obj[key].as_str().filter(|s| !s.is_empty())
}

fn names(obj: &Value, key: &str) -> Vec<String> {
    obj[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
        .map(str::to_owned)
        .collect()
}

fn split_env_vars(vars: Vec<String>) -> (Vec<String>, String) {
    let mut keys = Vec::new();
    let mut url = String::new();
    for name in vars {
        if name.ends_with("_URL") {
            if url.is_empty() {
                url = name;
            }
        } else {
            keys.push(name);
        }
    }
    (keys, url)
}

/// The order follows the upstream picker for adopted providers.
const CANONICAL: &[(&str, &str, &str, &str)] = &[
    ("openrouter", "OpenRouter", "API aggregator", "api_key"),
    ("anthropic", "Anthropic", "Claude models", "api_key"),
    (
        "openai-codex",
        "ChatGPT or Codex",
        "Codex with ChatGPT sign-in",
        "oauth_external",
    ),
    (
        "vertex",
        "Google Vertex AI",
        "Google Cloud service account or ADC",
        "vertex",
    ),
    ("bedrock", "AWS Bedrock", "AWS IAM or API key", "aws_sdk"),
    (
        "azure-foundry",
        "Azure Foundry",
        "Azure AI deployment",
        "api_key",
    ),
    ("custom", "Custom", "Custom endpoint", "api_key"),
];

/// auth_registry and optional_env contain local declarations only.
pub fn provider_catalog(
    registry: &Registry,
    auth_registry: &Value,
    optional_env: &Value,
    configured: impl Fn(&str) -> bool,
) -> Vec<ProviderDescriptor> {
    let hidden = registry.unlisted_provider_names(configured);
    let mut result = Vec::new();
    for &(slug, label, description, overlay) in CANONICAL {
        if !ADOPTED_PROVIDERS.contains(&slug) || hidden.contains(slug) {
            continue;
        }
        let profile = registry
            .get_provider_profile(slug)
            .map(|p| p.as_mapping())
            .unwrap_or(&Value::Null);
        let cfg = &auth_registry[slug];
        let auth = text(cfg, "auth_type")
            .or_else(|| text(profile, "auth_type"))
            .unwrap_or(overlay);
        let declared = names(cfg, "api_key_env_vars");
        let (keys, base) = if declared.is_empty() {
            split_env_vars(names(profile, "env_vars"))
        } else {
            (
                declared,
                text(cfg, "base_url_env_var").unwrap_or_default().to_owned(),
            )
        };
        let signup = text(profile, "signup_url")
            .or_else(|| {
                keys.first()
                    .and_then(|k| text(&optional_env[k.as_str()], "url"))
            })
            .unwrap_or_default();
        result.push(ProviderDescriptor {
            slug: slug.into(),
            label: text(profile, "display_name").unwrap_or(label).into(),
            description: text(profile, "description").unwrap_or(description).into(),
            auth_type: auth.into(),
            tab: tab_for_auth_type(auth),
            api_key_env_vars: keys,
            base_url_env_var: base,
            signup_url: signup.into(),
            order: result.len(),
        });
    }
    result
}

pub fn provider_catalog_by_slug(
    entries: impl IntoIterator<Item = ProviderDescriptor>,
) -> BTreeMap<String, ProviderDescriptor> {
    entries.into_iter().map(|d| (d.slug.clone(), d)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::ProviderProfile;
    use serde_json::json;

    #[test]
    fn registry_overrides_profile_and_display_fallbacks_are_local() {
        let mut registry = Registry::new();
        let p = ProviderProfile::from_mapping(&json!({
            "name":"anthropic", "display_name":"Claude", "env_vars":["X", "A_URL", "B_URL"]
        }))
        .unwrap();
        registry.register_provider(p).unwrap();
        let auth = json!({"anthropic":{"auth_type":"external_process","api_key_env_vars":["KEY"]}});
        let env = json!({"KEY":{"url":"https://example.org"}});
        let entries = provider_catalog(&registry, &auth, &env, |_| true);
        assert_eq!(entries.len(), ADOPTED_PROVIDERS.len());
        let map = provider_catalog_by_slug(entries);
        let a = &map["anthropic"];
        assert_eq!(a.tab, "accounts");
        assert_eq!(a.label, "Claude");
        assert_eq!(a.api_key_env_vars, ["KEY"]);
        assert_eq!(a.signup_url, "https://example.org");
        assert_eq!(map["bedrock"].tab, "keys");
        let fallback =
            provider_catalog_by_slug(provider_catalog(&registry, &Value::Null, &env, |_| true));
        assert_eq!(fallback["anthropic"].api_key_env_vars, ["X"]);
        assert_eq!(fallback["anthropic"].base_url_env_var, "A_URL");
    }
}
