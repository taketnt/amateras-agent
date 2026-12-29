use crate::providers::Registry;
use serde_json::{json, Value};
pub const TERMINAL_SETUP_AUTH_METHOD_ID: &str = "amateras-setup";

/// Credential availability comes from the trusted local runtime, never from ACP.
pub fn detect_provider(registry: &Registry, configured: &str, available: bool) -> Option<String> {
    let key = configured.trim().to_ascii_lowercase();
    if !available
        || !matches!(
            key.as_str(),
            "anthropic"
                | "azure-foundry"
                | "bedrock"
                | "custom"
                | "openai-codex"
                | "openrouter"
                | "vertex"
        )
    {
        return None;
    }
    registry.get_provider_profile(&key).map(|_| key)
}

pub fn build_auth_methods(registry: &Registry, configured: &str, available: bool) -> Vec<Value> {
    let mut methods = vec![];
    if let Some(name) = detect_provider(registry, configured, available) {
        methods.push(
            json!({"id":name,"name":format!("{name} runtime credentials"),
            "description":format!("Use the configured {name} runtime credentials for Amateras.")}),
        );
    }
    methods.push(json!({"id":TERMINAL_SETUP_AUTH_METHOD_ID, "name":"Configure Amateras provider",
        "type":"terminal","args":["--setup"],"description":"Open the local Amateras provider setup."}));
    methods
}
