//! Static vertex provider description. Registration is explicit and never reads credentials.
use crate::providers::{__init__::Registry, base::ProviderProfile};
use serde_json::json;

pub fn profile() -> Result<ProviderProfile, String> {
    ProviderProfile::from_mapping(&json!({
        "name": "vertex",
        "api_mode": "chat_completions",
        "base_url": "https://aiplatform.googleapis.com",
        "auth_type": "vertex",
        "env_vars": [],
        "supports_model_listing": false,
        "aliases": [
            "google-vertex",
            "vertex-ai",
            "gcp-vertex",
            "vertexai"
        ],
        "default_aux_model": "google/gemini-3.6-flash",
        "models_dev_id": "google-vertex"
    }))
}
pub fn register(registry: &mut Registry) -> Result<(), String> {
    registry.register_provider(profile()?)
}

use serde_json::Value;
pub fn build_extra_body(model: &str, reasoning: &Value) -> Value {
    use crate::agent::{
        gemini_model_family::snake_case_gemini_thinking_config,
        reasoning_effort::gemini_thinking_config,
    };
    match gemini_thinking_config(model, reasoning)
        .and_then(|raw| snake_case_gemini_thinking_config(&raw))
    {
        Some(config) => json!({"extra_body":{"google":{"thinking_config":config}}}),
        None => json!({}),
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn vertex_aliases() {
        let mut registry = Registry::new();
        register(&mut registry).unwrap();
        let profile = registry.get_provider_profile("vertex").unwrap();
        assert_eq!(profile.as_mapping()["auth_type"], "vertex");
        assert_eq!(profile.as_mapping()["env_vars"], json!([]));
        assert!(profile.models_endpoint(None).is_none());
        for name in [
            "vertex",
            "google-vertex",
            "vertex-ai",
            "gcp-vertex",
            "vertexai",
        ] {
            assert!(registry.get_provider_profile(name).is_some());
        }
        assert_eq!(
            build_extra_body("google/gemini-4-hydrogen", &json!({"effort":"max"})),
            json!({"extra_body":{"google":{"thinking_config":{"thinking_level":"xhigh","include_thoughts":true}}}})
        );
        assert_eq!(
            build_extra_body("gemini-2.5-pro", &json!({"enabled":false}))["extra_body"]["google"]
                ["thinking_config"]["thinking_budget"],
            0
        );
        assert_eq!(build_extra_body("other", &json!({})), json!({}));
    }
}
