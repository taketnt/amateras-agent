//! Static custom provider description. Registration is explicit and never reads credentials.
use crate::providers::{__init__::Registry, base::ProviderProfile};
use serde_json::json;

pub fn profile() -> Result<ProviderProfile, String> {
    ProviderProfile::from_mapping(&json!({
        "name": "custom",
        "api_mode": "chat_completions",
        "base_url": "",
        "auth_type": "api_key",
        "env_vars": [],
        "supports_model_listing": true,
        "aliases": [
            "ollama",
            "local",
            "vllm",
            "llamacpp",
            "llama.cpp",
            "llama-cpp"
        ]
    }))
}
pub fn register(registry: &mut Registry) -> Result<(), String> {
    registry.register_provider(profile()?)
}

use serde_json::Value;
pub const OPENAI_COMPAT_WIRE_EFFORTS: [&str; 7] =
    ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
pub fn default_reasoning_config() -> Value {
    json!({"enabled":true,"effort":"medium"})
}
fn endpoint(raw: &str) -> Option<(String, Option<u16>)> {
    let raw = raw.trim();
    let authority = raw
        .split_once("://")
        .map_or(raw, |(_, s)| s)
        .split(['/', '?', '#'])
        .next()?;
    if authority.is_empty() || authority.contains('@') || authority.chars().any(char::is_whitespace)
    {
        return None;
    }
    let (host, port) = if authority.starts_with('[') {
        let (ip, tail) = authority.strip_prefix('[')?.split_once(']')?;
        ip.parse::<std::net::Ipv6Addr>().ok()?;
        (
            ip,
            if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':')?)
            },
        )
    } else if let Some((domain, port)) = authority.split_once(':') {
        (domain, Some(port))
    } else {
        (authority, None)
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some((host, port.map(str::parse::<u16>).transpose().ok()?))
}
pub fn looks_like_ollama_endpoint(url: &str) -> bool {
    endpoint(url)
        .is_some_and(|(host, port)| port == Some(11434) || host.split('.').any(|p| p == "ollama"))
}
pub fn always_thinks(model: &str) -> bool {
    matches!(
        model
            .trim()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "minimax-m4" | "minimax-m3.1-flash"
    )
}
pub fn build_api_kwargs_extras(
    model: &str,
    url: &str,
    reasoning: &Value,
    num_ctx: Option<u64>,
) -> (Value, Value) {
    let (mut body, mut top) = (json!({}), json!({}));
    if let Some(n) = num_ctx.filter(|n| *n > 0) {
        body["options"] = json!({"num_ctx":n})
    }
    if reasoning.is_object() {
        let effort = reasoning["effort"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if effort == "none" || reasoning["enabled"] == false {
            top["reasoning_effort"] = json!(if always_thinks(model) { "low" } else { "none" });
            if looks_like_ollama_endpoint(url) {
                body["think"] = json!(false)
            }
        } else if !effort.is_empty() {
            let wire = if endpoint(url).is_some_and(|(host, _)| host == "api.groq.com") {
                "default"
            } else if matches!(effort.as_str(), "ultra" | "persistent") {
                "max"
            } else {
                effort.as_str()
            };
            top["reasoning_effort"] = json!(wire);
        }
    }
    (body, top)
}
pub fn supplied_models(base_url: &str, page: &Value) -> Option<Vec<String>> {
    endpoint(base_url)?;
    Some(
        page["data"]
            .as_array()?
            .iter()
            .filter_map(|m| m["id"].as_str())
            .map(String::from)
            .collect(),
    )
}
