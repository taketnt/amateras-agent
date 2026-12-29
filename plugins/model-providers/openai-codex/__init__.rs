//! Static openai-codex provider description. Registration is explicit and never reads credentials.
use crate::providers::{__init__::Registry, base::ProviderProfile};
use serde_json::json;

pub fn profile() -> Result<ProviderProfile, String> {
    ProviderProfile::from_mapping(&json!({
        "name": "openai-codex",
        "api_mode": "codex_responses",
        "base_url": "https://chatgpt.com/backend-api/codex",
        "auth_type": "oauth_external",
        "env_vars": [],
        "supports_model_listing": true,
        "aliases": [
            "codex",
            "openai_codex"
        ]
    }))
}
pub fn register(registry: &mut Registry) -> Result<(), String> {
    registry.register_provider(profile()?)
}
