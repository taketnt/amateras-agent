//! Static bedrock provider description. Registration is explicit and never reads credentials.
use crate::providers::{__init__::Registry, base::ProviderProfile};
use serde_json::json;

pub fn profile() -> Result<ProviderProfile, String> {
    ProviderProfile::from_mapping(&json!({
        "name": "bedrock",
        "api_mode": "bedrock_converse",
        "base_url": "https://bedrock-runtime.us-east-1.amazonaws.com",
        "auth_type": "aws_sdk",
        "env_vars": [],
        "supports_model_listing": false,
        "aliases": [
            "aws",
            "aws-bedrock",
            "amazon-bedrock",
            "amazon"
        ],
        "models_dev_id": "amazon-bedrock"
    }))
}
pub fn register(registry: &mut Registry) -> Result<(), String> {
    registry.register_provider(profile()?)
}
