//! Resolve an explicit provider to inert routing metadata. Authentication and
//! request execution stay outside this module. No fallback or environment lookup.
use super::{
    config_model_section::normalize_root_model_keys,
    providers::{canonical_provider, get_provider},
    route_identity::normalize_route_base_url,
    runtime_provider_backends::backend_endpoint,
    runtime_provider_custom::{enabled, model_capabilities, resolve_named_custom},
};
use serde_json::Value;

#[derive(Clone, PartialEq)]
pub struct RuntimeProvider {
    pub provider: String,
    pub requested_provider: String,
    pub model: String,
    pub api_mode: String,
    pub base_url: String,
    pub capabilities: Value,
}

pub fn parse_api_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "openai" | "openai_chat" | "chat" | "chat_completions" => Some("chat_completions"),
        "anthropic" | "anthropic_messages" | "messages" => Some("anthropic_messages"),
        "responses" | "codex_responses" | "openai_responses" => Some("codex_responses"),
        "bedrock_converse" | "converse" => Some("bedrock_converse"),
        "codex_app_server" => Some("codex_app_server"),
        _ => None,
    }
}

fn clean(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

pub fn resolve_requested_provider(requested: Option<&str>, config: &Value) -> Option<String> {
    clean(requested)
        .or_else(|| clean(config["model"]["provider"].as_str()))
        .or_else(|| clean(config["provider"].as_str()))
        .map(str::to_lowercase)
}

fn supported_mode(id: &str, raw: Option<&str>, model: &str) -> Result<String, &'static str> {
    let default = get_provider(id).map_err(|_| "unavailable provider")?;
    let mode = match clean(raw) {
        Some(v) => parse_api_mode(v).ok_or("unknown API mode")?,
        None if id == "azure-foundry" && model.to_ascii_lowercase().starts_with("claude-") => {
            "anthropic_messages"
        }
        None => default.as_mapping()["api_mode"]
            .as_str()
            .ok_or("missing API mode")?,
    };
    let supported = match id {
        "custom" | "azure-foundry" => matches!(
            mode,
            "chat_completions" | "anthropic_messages" | "codex_responses"
        ),
        "openai-codex" => matches!(mode, "codex_responses" | "codex_app_server"),
        "anthropic" => mode == "anthropic_messages",
        "bedrock" => mode == "bedrock_converse",
        "openrouter" | "vertex" => mode == "chat_completions",
        _ => false,
    };
    if !supported {
        return Err("API mode unavailable for this provider");
    }
    Ok(mode.to_owned())
}

pub fn resolve_runtime_provider(
    config: &Value,
    requested: Option<&str>,
    explicit_base_url: Option<&str>,
    target_model: Option<&str>,
) -> Result<RuntimeProvider, &'static str> {
    let root = normalize_root_model_keys(config);
    let section = &root["model"];
    let raw = resolve_requested_provider(requested, &root).ok_or("select an explicit provider")?;
    if matches!(
        raw.as_str(),
        "auto" | "openai" | "nous" | "nous-portal" | "nousresearch"
    ) {
        return Err("provider not enabled");
    }
    let saved = clean(section["provider"].as_str()).unwrap_or("");
    let same_owner = raw.eq_ignore_ascii_case(saved)
        || (canonical_provider(&raw).is_some()
            && canonical_provider(&raw) == canonical_provider(saved));
    let model = clean(target_model)
        .or_else(|| {
            same_owner
                .then(|| clean(section["default"].as_str()).or_else(|| clean(section.as_str())))
                .flatten()
        })
        .unwrap_or("");
    let explicit = clean(explicit_base_url);
    if let Some(named) = resolve_named_custom(&root, &raw, clean(Some(model)))? {
        if explicit.is_some_and(|url| {
            normalize_route_base_url(url) != normalize_route_base_url(&named.base_url)
        }) {
            return Err("custom endpoint override conflicts with selected provider");
        }
        let mode = supported_mode("custom", named.mode.as_deref(), &named.model)?;
        let url = backend_endpoint("custom", Some(&named.base_url), &root, &mode)?;
        return Ok(RuntimeProvider {
            provider: named.identity,
            requested_provider: raw,
            model: named.model,
            api_mode: mode,
            base_url: url,
            capabilities: named.capabilities,
        });
    }
    let id = canonical_provider(&raw).ok_or("provider not enabled")?;
    let entry = &root["providers"][id];
    if !enabled(entry) || !enabled(&root["providers"][&raw]) {
        return Err("provider disabled");
    }
    let configured = (if same_owner {
        clean(section["base_url"].as_str())
    } else {
        None
    })
    .or_else(|| match id {
        "custom" | "azure-foundry" => super::runtime_provider_custom::entry_url(entry),
        _ => None,
    });
    let mut mode = if same_owner {
        clean(section["api_mode"].as_str())
    } else {
        None
    };
    if id == "custom" && mode.and_then(parse_api_mode) == Some("codex_responses") {
        mode = None;
    }
    if id == "bedrock" && explicit.is_some() {
        return Err("use the configured AWS region for Bedrock");
    }
    let api_mode = supported_mode(id, mode, model)?;
    let base_url = backend_endpoint(id, explicit.or(configured), &root, &api_mode)?;
    Ok(RuntimeProvider {
        provider: id.to_owned(),
        requested_provider: raw,
        model: model.to_owned(),
        api_mode,
        base_url,
        capabilities: model_capabilities(entry, model),
    })
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        api_mode,
        openai_runtime,
        base_url,
        api_key,
    }
    Cfg {
        default,
        model,
        provider,
        base_url,
    }
    FullCfg {
        providers,
    }
}

pub fn matches_vertex_names(value: &str) -> bool {
    matches!(
        value,
        "vertex" | "google-vertex" | "vertex-ai" | "gcp-vertex" | "vertexai"
    )
}

pub const ORDERED_LOCAL_BYPASS_CLOUD_HOSTS: &[&str] =
    &["openrouter.ai", "anthropic.com", "openai.com"];

pub fn lookup_host_mandated_api_modes(key: &str) -> Option<&'static str> {
    match key {
        "api.x.ai" | "cli-chat-proxy.grok.com" | "api.meta.ai" | "api.router.com" => {
            Some("codex_responses")
        }
        "api.actual.inc" => Some("chat_completions"),
        "api.anthropic.com" => Some("anthropic_messages"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        model || "",
        provider || "",
    }
    State {
        expires_at,
        inference_base_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        base_url || "",
    }
    ModelCfg {
        base_url || "",
        openai_runtime || "",
    }
    Runtime {
        source,
    }
}

crate::native::inputs::required! {
    Cfg {
        model,
    }
    Creds {
        base_url,
    }
    ModelCfg {
        default_field ["default"],
    }
    Rt {
        command,
    }
    Runtime {
        provider,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    State {
        agent_key_expires_at_or_expires_at ["agent_key_expires_at", "expires_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        default_field ["default"],
        model,
        provider,
    }
    Frozen {
        model,
    }
    FullCfg {
        providers,
    }
    ModelCfg {
        api_mode,
    }
    Primary {
        provider,
    }
    State {
        agent_key || "",
        agent_key_expires_at,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_default ["default"],
        set_provider ["provider"],
    }
    Runtime {
        set_api_mode ["api_mode"],
        set_provider ["provider"],
        set_requested_provider ["requested_provider"],
    }
}

crate::native::inputs::checks! {
    Cfg {
        has_default ["default"] truthy,
        has_model ["model"] truthy,
    }
    Runtime {
        provider_is_custom ["provider"] eq => "custom",
        provider_is_not_custom ["provider"] ne => "custom",
    }
}

crate::native::inputs::normalized! {
    Cfg {
        base_url_strip ["base_url"] trim false true => "",
    }
    Entry {
        model_strip ["model"] trim false true => "",
        provider_strip_lower ["provider"] trim_lower false true => "",
    }
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
        openai_runtime_strip_lower ["openai_runtime"] trim_lower true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    State {
        agent_key_strip ["agent_key"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_switch_does_not_inherit_old_endpoint() {
        let cfg = json!({"model":{"provider":"custom","base_url":"http://localhost:8000","default":"private"}});
        let selected = resolve_runtime_provider(&cfg, Some("claude"), None, None).unwrap();
        assert_eq!(selected.base_url, "https://api.anthropic.com");
        assert_eq!(selected.model, "");
        assert_eq!(selected.api_mode, "anthropic_messages");
        assert!(resolve_runtime_provider(&cfg, Some("openai"), None, None).is_err());
    }

    #[test]
    fn disabled_and_unspecified_remain_unresolved() {
        let cfg = json!({"providers":{"openrouter":{"enabled":false}}});
        assert!(resolve_runtime_provider(&cfg, Some("or"), None, None).is_err());
        assert!(resolve_runtime_provider(&cfg, None, None, None).is_err());
        assert!(resolve_runtime_provider(&cfg, Some("custom"), None, None).is_err());
    }
}
