//! Approved CLI provider identities and local descriptors.
use crate::{plugins::model_providers as bundled, providers::ProviderProfile};
use std::collections::BTreeSet;

pub fn canonical_provider(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "anthropic" | "claude" | "claude-code" | "claude-oauth" => Some("anthropic"),
        "openai-codex" | "codex" | "openai_codex" | "chatgpt" | "chatgpt-codex" => {
            Some("openai-codex")
        }
        "azure-foundry" | "azure" | "azure-ai-foundry" | "azure-ai" => Some("azure-foundry"),
        "aws" | "aws-bedrock" | "amazon-bedrock" | "amazon" | "bedrock" => Some("bedrock"),
        "vertex" | "google-vertex" | "vertex-ai" | "gcp-vertex" | "vertexai" => Some("vertex"),
        "openrouter" | "or" => Some("openrouter"),
        "custom" | "ollama" | "local" | "vllm" | "llamacpp" | "llama.cpp" | "llama-cpp" => {
            Some("custom")
        }
        _ => None,
    }
}

pub fn get_provider(raw: &str) -> Result<ProviderProfile, String> {
    match canonical_provider(raw) {
        Some("anthropic") => bundled::anthropic::__init__::profile(),
        Some("openai-codex") => bundled::openai_codex::__init__::profile(),
        Some("azure-foundry") => bundled::azure_foundry::__init__::profile(),
        Some("bedrock") => bundled::bedrock::__init__::profile(),
        Some("vertex") => bundled::vertex::__init__::profile(),
        Some("custom") => bundled::custom::__init__::profile(),
        Some("openrouter") => bundled::openrouter::__init__::profile(),
        _ => Err("unavailable provider".into()),
    }
}

pub fn get_label(raw: &str) -> Option<&'static str> {
    match canonical_provider(raw)? {
        "anthropic" => Some("Anthropic"),
        "openai-codex" => Some("ChatGPT or Codex Subscription"),
        "azure-foundry" => Some("Azure Foundry"),
        "bedrock" => Some("AWS Bedrock"),
        "vertex" => Some("Google Vertex AI"),
        "custom" => Some("Custom endpoint"),
        "openrouter" => Some("OpenRouter"),
        _ => None,
    }
}

pub fn is_aggregator(raw: &str) -> bool {
    canonical_provider(raw) == Some("openrouter")
        || raw.trim().to_ascii_lowercase().starts_with("custom:")
}

pub fn custom_provider_slug(display_name: &str, key: &str) -> String {
    let id = if key.trim().is_empty() {
        display_name
    } else {
        key
    };
    let normalized = id.trim().to_lowercase().replace(' ', "-");
    if normalized.starts_with("custom:") {
        normalized
    } else {
        format!("custom:{normalized}")
    }
}

pub fn custom_provider_aliases(display_name: &str, key: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for value in [display_name, key] {
        let raw = value.trim().to_lowercase();
        if raw.is_empty() {
            continue;
        }
        let norm = raw.replace(' ', "-");
        result.insert(raw);
        result.insert(custom_provider_slug(&norm, ""));
        if let Some(tail) = norm.strip_prefix("custom:").filter(|s| !s.is_empty()) {
            result.insert(tail.to_owned());
            result.insert(format!("custom:{norm}"));
        }
        result.insert(norm);
    }
    result
}

crate::native::records::record! {
    pub struct ProviderDef {
        id: String,
        name: String,
        transport: String,
        api_key_env_vars: Vec<String>,
        base_url: String => "",
        base_url_env_var: String => "",
        is_aggregator: bool => false,
        auth_type: String => "api_key",
        doc: String => "",
        source: String => "",
    }
}

pub fn matches_flat_namespace_resellers(value: &str) -> bool {
    matches!(value, "opencode-go" | "opencode")
}

pub fn matches_host_identity_alias_exceptions(value: &str) -> bool {
    matches!(value, "openai")
}

pub fn matches_responses_native_hosts(value: &str) -> bool {
    matches!(value, "api.meta.ai" | "api.router.com")
}

pub fn lookup_transport_to_api_mode(key: &str) -> Option<&'static str> {
    match key {
        "openai_chat" => Some("chat_completions"),
        "anthropic_messages" => Some("anthropic_messages"),
        "codex_responses" => Some("codex_responses"),
        "bedrock_converse" => Some("bedrock_converse"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api => "",
        base_url => "",
        transport => "openai_chat",
        url => "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        provider_key || "",
    }
}

crate::native::inputs::normalized! {
    Entry {
        key_env_strip ["key_env"] trim false true => "",
        name_strip ["name"] trim false true => "",
        provider_key_strip ["provider_key"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_aliases_are_consistent() {
        for &name in crate::providers::ADOPTED_PROVIDERS {
            let profile = get_provider(name).unwrap();
            assert_eq!(profile.name(), name);
            for alias in profile.aliases() {
                assert_eq!(canonical_provider(alias), Some(name));
            }
        }
        assert_eq!(canonical_provider(" auto "), None);
        assert_eq!(canonical_provider(" CHATGPT "), Some("openai-codex"));
    }

    #[test]
    fn named_endpoint_preserves_identity() {
        let aliases = custom_provider_aliases("My Model", "custom:mine");
        assert!(aliases.contains("custom:my-model"));
        assert!(aliases.contains("mine"));
        assert_eq!(
            custom_provider_slug("ignored", "custom:mine"),
            "custom:mine"
        );
    }
}
