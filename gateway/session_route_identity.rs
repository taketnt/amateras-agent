//! Offline endpoint comparison. An automatic route is not proof of credential ownership.
use crate::hermes_cli::route_identity::normalize_route_base_url;
use serde_json::Value;

pub const ROUTE_BOUND_KEYS: [&str; 9] = [
    "provider",
    "base_url",
    "api_mode",
    "context_length",
    "api_key",
    "api",
    "api_key_from",
    "key_env",
    "api_key_env",
];

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default().trim()
}
fn slug(name: &str) -> String {
    name.trim().to_lowercase().replace(' ', "-")
}
fn named<'a>(name: &str, config: &'a Value) -> Option<(String, &'a str)> {
    let key = name.strip_prefix("custom:").unwrap_or(name);
    if key.is_empty() {
        return None;
    }
    let matching = |v: &Value| v["enabled"] != false && !field(v, "base_url").is_empty();
    if let Some(entries) = config["providers"].as_object() {
        for (k, v) in entries {
            if slug(k) == key && matching(v) {
                return Some((format!("custom:{key}"), field(v, "base_url")));
            }
        }
    }
    if matches!(
        name,
        "anthropic"
            | "openrouter"
            | "openai-codex"
            | "bedrock"
            | "vertex"
            | "custom"
            | "azure-foundry"
    ) {
        return None;
    }
    for v in config["custom_providers"].as_array()? {
        if slug(field(v, "name")) == key && matching(v) {
            return Some((format!("custom:{key}"), field(v, "base_url")));
        }
    }
    None
}

pub fn configured_entry_key(identity: &str, config: &Value) -> Option<String> {
    let n = identity.trim().to_lowercase();
    let key = n.strip_prefix("custom:")?;
    named(&n, config).map(|_| key.to_owned())
}

pub fn resolved_route(model: &Value, config: &Value) -> (String, String) {
    let name = field(model, "provider").to_lowercase();
    if matches!(name.as_str(), "" | "auto") {
        return ("auto".into(), String::new());
    }
    let mut url = field(model, "base_url");
    let identity = if let Some((id, base)) = named(&name, config) {
        if url.is_empty() {
            url = base
        }
        id
    } else {
        match name.as_str() {
            "ollama" | "vllm" => "custom".into(),
            "deep-infra" => "deepinfra".into(),
            _ => name,
        }
    };
    (identity, url.trim_end_matches('/').into())
}

pub fn profile_route_identity(config: &Value) -> String {
    let model = &config["model"];
    if matches!(
        field(model, "provider").to_ascii_lowercase().as_str(),
        "" | "auto"
    ) && !field(model, "base_url").is_empty()
    {
        return "custom".into();
    }
    resolved_route(model, config).0
}

pub fn same_route(a: &Value, b: &Value, config: &Value) -> bool {
    let (left, url) = resolved_route(a, config);
    let (right, other) = resolved_route(b, config);
    if left == "auto" || right == "auto" {
        return true;
    }
    if url.is_empty() && other.is_empty() {
        return left == right;
    }
    normalize_route_base_url(&url) == normalize_route_base_url(&other)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
    ModelCfg {
        provider,
        base_url,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
        name || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        base_url || "",
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        provider_key || "",
    }
    Held {
        base_url || "",
        provider || "",
    }
}

crate::native::inputs::assign! {
    Held {
        set_provider ["provider"] => "custom",
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim true true => "",
    }
    Held {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}
