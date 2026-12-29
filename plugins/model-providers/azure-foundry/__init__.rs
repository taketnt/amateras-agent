//! Static azure-foundry provider description. Registration is explicit and never reads credentials.
use crate::providers::{__init__::Registry, base::ProviderProfile};
use serde_json::json;

pub fn profile() -> Result<ProviderProfile, String> {
    ProviderProfile::from_mapping(&json!({
        "name": "azure-foundry",
        "api_mode": "chat_completions",
        "base_url": "",
        "auth_type": "api_key",
        "env_vars": [
            "AZURE_FOUNDRY_API_KEY",
            "AZURE_FOUNDRY_BASE_URL"
        ],
        "supports_model_listing": true,
        "aliases": [
            "azure",
            "azure-ai-foundry",
            "azure-ai"
        ],
        "display_name": "Azure Foundry",
        "description": "Microsoft Foundry with an OpenAI-compatible resource endpoint",
        "signup_url": "https://ai.azure.com/"
    }))
}
pub fn register(registry: &mut Registry) -> Result<(), String> {
    registry.register_provider(profile()?)
}
