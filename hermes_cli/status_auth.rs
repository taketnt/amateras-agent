//! Status consumes presence metadata only. Credentials never enter a display row.
use super::provider_auth_health::{AuthHealthStatus, ProviderAuthHealth};
use crate::providers::{Registry, ADOPTED_PROVIDERS};
use std::collections::BTreeSet;

pub fn label(provider: &str) -> &'static str {
    match provider {
        "openai-codex" => "OpenAI Codex",
        "anthropic" => "Anthropic",
        "openrouter" => "OpenRouter",
        "azure-foundry" => "Azure Foundry",
        "bedrock" => "Amazon Bedrock",
        "vertex" => "Vertex AI",
        "custom" => "Custom",
        "auto" => "Auto",
        _ => "Unknown",
    }
}

#[derive(Default)]
pub struct AuthFacts {
    /// Names of configured variables, never their contents.
    pub configured_names: BTreeSet<String>,
    pub pool_names: BTreeSet<String>,
    pub authenticated: BTreeSet<String>,
    pub oauth: Vec<ProviderAuthHealth>,
}

impl AuthFacts {
    pub fn authenticated_provider_names(&self) -> Vec<&'static str> {
        ADOPTED_PROVIDERS
            .iter()
            .copied()
            .filter(|&name| {
                self.authenticated.contains(name)
                    || self
                        .oauth
                        .iter()
                        .any(|h| h.provider == name && h.status == AuthHealthStatus::Healthy)
            })
            .map(label)
            .collect()
    }

    pub fn render_api_keys(&self, registry: &Registry) -> Vec<String> {
        let mut rows = vec!["API Keys".into()];
        for &provider in ADOPTED_PROVIDERS {
            let Some(profile) = registry.get_provider_profile(provider) else {
                continue;
            };
            let names: Vec<_> = profile
                .strings("secret_env_vars")
                .chain(
                    profile
                        .strings("env_vars")
                        .filter(|s| s.ends_with("_API_KEY")),
                )
                .collect();
            if names.is_empty() {
                continue;
            }
            let status = if names.iter().any(|&k| self.configured_names.contains(k)) {
                "configured"
            } else if names.iter().any(|&k| self.pool_names.contains(k)) {
                "(auth pool)"
            } else {
                "not configured"
            };
            rows.push(format!("  {}: {status}", label(provider)));
        }
        if self.configured_names.contains("EXA_API_KEY") {
            rows.push("  Exa: configured".into());
        }
        rows
    }

    pub fn render_auth_providers(&self) -> Vec<String> {
        let mut rows = vec!["Auth Providers".into()];
        for h in &self.oauth {
            if !ADOPTED_PROVIDERS.contains(&h.provider.as_str())
                || h.status == AuthHealthStatus::Absent
            {
                continue;
            }
            let label = label(&h.provider);
            rows.push(format!("  {label}: {}", h.status.as_str()));
            if let Some(reason) = h.reason {
                rows.push(format!("    {}", reason.detail()));
            }
        }
        rows
    }
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        base_url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_only_lists_known_configured_services() {
        let mut facts = AuthFacts::default();
        facts
            .authenticated
            .extend(["anthropic".into(), "unsupported".into()]);
        facts.configured_names.insert("EXA_API_KEY".into());
        assert_eq!(facts.authenticated_provider_names(), ["Anthropic"]);
        let lines = facts.render_api_keys(&Registry::new()).join("\n");
        assert!(lines.contains("Exa: configured") && !lines.contains("EXA_API_KEY"));
    }
}
