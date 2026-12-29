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
    let name = model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !reasoning.is_object() || !name.starts_with("gemini") {
        return json!({});
    }
    let effort = reasoning["effort"]
        .as_str()
        .unwrap_or("medium")
        .trim()
        .to_ascii_lowercase();
    let disabled = reasoning["enabled"] == false || effort == "none";
    let high = matches!(
        effort.as_str(),
        "high" | "xhigh" | "max" | "ultra" | "persistent"
    );
    let helium = name.starts_with("gemini-helium") || name.starts_with("gemini-4-helium");
    let major = name
        .strip_prefix("gemini-")
        .and_then(|s| s.split(['.', '-']).next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or_default();
    let mut config = json!({"include_thoughts":!disabled});
    if major >= 4 || helium {
        let xhigh =
            helium || name.starts_with("gemini-4-hydrogen") || name.starts_with("gemini-4-neon");
        let level = if disabled || effort == "minimal" {
            if helium {
                "minimal"
            } else {
                "low"
            }
        } else if effort == "low" {
            "low"
        } else if high && xhigh && effort != "high" {
            "xhigh"
        } else if high {
            "high"
        } else {
            "medium"
        };
        config["thinking_level"] = json!(level)
    } else if name.starts_with("gemini-2.5-") {
        if disabled {
            config["thinking_budget"] = json!(0)
        }
    } else if major >= 3 || name.ends_with("-latest") {
        let level = if disabled {
            "low"
        } else if high {
            "high"
        } else if name.contains("pro") || matches!(effort.as_str(), "minimal" | "low") {
            "low"
        } else {
            "medium"
        };
        config["thinking_level"] = json!(level)
    }
    json!({"extra_body":{"google":{"thinking_config":config}}})
}
