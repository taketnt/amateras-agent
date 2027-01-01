//! Resolve named local declarations without reading their secrets or request headers.
use super::{
    providers::{canonical_provider, custom_provider_aliases, custom_provider_slug},
    route_identity::normalize_route_base_url,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct CustomRoute {
    pub identity: String,
    pub base_url: String,
    pub model: String,
    pub mode: Option<String>,
    pub capabilities: Value,
}

fn text<'a>(entry: &'a Value, fields: &[&str]) -> Option<&'a str> {
    fields
        .iter()
        .filter_map(|&k| entry[k].as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
}

pub fn entry_url(entry: &Value) -> Option<&str> {
    text(entry, &["api", "url", "base_url"])
}

pub fn enabled(entry: &Value) -> bool {
    match entry.get("enabled") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "true" | "on" | "yes" | "1"
        ),
        Some(v) => v.as_u64() == Some(1),
    }
}

pub fn model_capabilities(entry: &Value, model: &str) -> Value {
    let mut caps = json!({});
    for block in [&entry["capabilities"], &entry["models"][model]] {
        if let Some(values) = block.as_object() {
            for (name, flag) in values {
                if flag.is_boolean() {
                    caps[name] = flag.clone();
                }
            }
        }
    }
    caps
}

pub fn entry_serves_model(entry: &Value, target: &str) -> bool {
    let eq = |s: &str| !target.is_empty() && s.trim().eq_ignore_ascii_case(target);
    if ["model", "default_model"]
        .iter()
        .any(|&k| entry[k].as_str().is_some_and(eq))
    {
        return true;
    }
    match &entry["models"] {
        Value::Object(models) => models.keys().any(|k| eq(k)),
        Value::Array(models) => models.iter().any(|m| {
            m.as_str()
                .or_else(|| text(m, &["id", "name"]))
                .is_some_and(eq)
        }),
        _ => false,
    }
}

fn entries(cfg: &Value) -> impl Iterator<Item = (&str, &Value)> {
    let current = cfg["providers"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v));
    let legacy = cfg["custom_providers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| ("", v));
    current
        .chain(legacy)
        .filter(|(_, v)| v.is_object() && entry_url(v).is_some())
}

pub fn find_custom_provider_identity(
    cfg: &Value,
    url: &str,
    model: Option<&str>,
) -> Option<String> {
    let wanted = normalize_route_base_url(url.trim());
    let matches: BTreeSet<_> = entries(cfg)
        .filter(|(_, v)| {
            enabled(v)
                && entry_url(v).is_some_and(|u| normalize_route_base_url(u) == wanted)
                && model.is_none_or(|m| entry_serves_model(v, m))
        })
        .map(|(key, v)| custom_provider_slug(text(v, &["name"]).unwrap_or(key), key))
        .filter(|id| id != "custom:")
        .collect();
    if matches.len() == 1 {
        matches.into_iter().next()
    } else {
        None
    }
}

pub fn resolve_named_custom(
    cfg: &Value,
    requested: &str,
    target: Option<&str>,
) -> Result<Option<CustomRoute>, &'static str> {
    let query = requested.trim().to_lowercase().replace(' ', "-");
    if canonical_provider(&query).is_some() || query.is_empty() || query == "auto" {
        return Ok(None);
    }
    let mut found = None;
    for (key, entry) in entries(cfg) {
        let name = text(entry, &["name"]).unwrap_or(key);
        if !custom_provider_aliases(name, key).contains(&query) {
            continue;
        }
        if !enabled(entry) {
            return Err("custom provider disabled");
        }
        if found.is_some() {
            return Err("ambiguous custom provider");
        }
        let url = entry_url(entry).ok_or("missing custom endpoint")?;
        super::runtime_provider_backends::validate_endpoint("custom", url)?;
        let model = target
            .filter(|s| !s.trim().is_empty())
            .or_else(|| text(entry, &["model", "default_model"]))
            .unwrap_or("")
            .trim()
            .to_owned();
        let identity = custom_provider_slug(name, key);
        if identity.chars().any(char::is_control) || identity == "custom:" {
            return Err("invalid custom identity");
        }
        found = Some(CustomRoute {
            identity,
            base_url: url.trim_end_matches('/').to_string(),
            mode: text(entry, &["api_mode"]).map(str::to_owned),
            capabilities: model_capabilities(entry, &model),
            model,
        });
    }
    Ok(found)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_INFERENCE_PROVIDER",
        InputType::Text,
        None,
    )]
};

crate::hermes_cli::config::readers! {
    ModelCfg {
        base_url,
        provider,
        auth_mode,
        api_key,
        api,
    }
    Config {
        providers,
        custom_providers,
        local_runtime_enabled ["local_runtime", "enabled"],
    }
}

pub fn matches_llamacpp_aliases(value: &str) -> bool {
    matches!(value, "llamacpp" | "llama.cpp" | "llama-cpp")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api,
        api_mode,
        capabilities,
        default_model => "",
        extra_body,
        model => "",
        models,
        transport,
        url,
    }
    Item {
        id,
        name,
    }
    Result {
        request_overrides || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        local_runtime || {},
    }
    CustomProvider {
        api_mode,
        base_url => "",
        extra_body,
        model,
        name,
    }
}

crate::native::inputs::required! {
    Endpoint {
        base_url,
    }
    Entry {
        name,
    }
    Result {
        api_mode,
        base_url,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    CustomProvider {
        provider_key_or_name ["provider_key", "name"],
    }
    Entry {
        api_mode_or_transport ["api_mode", "transport"],
        api_or_url_or_base_url ["api", "url", "base_url"],
        provider_key_or_name ["provider_key", "name"],
    }
    Item {
        id_or_name ["id", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        custom_providers,
        providers,
    }
    CustomProvider {
        provider_key,
    }
    ModelCfg {
        api,
        base_url,
        provider,
    }
}

crate::native::inputs::assign! {
    PoolResult {
        set_source ["source"] => "direct-alias",
    }
    Result {
        set_api_mode ["api_mode"],
        set_base_url ["base_url"],
        set_capabilities ["capabilities"],
        set_extra_body ["extra_body"],
        set_key_cmd ["key_cmd"],
        set_key_env ["key_env"],
        set_model ["model"],
        set_provider_key ["provider_key"],
        set_request_overrides ["request_overrides"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_base_url ["base_url"] truthy,
        has_url ["url"] truthy,
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim true true => "",
    }
    ModelCfg {
        provider_lower ["provider"] lower false false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capabilities_and_case_sensitive_path() {
        let cfg = json!({"providers":{"lab":{"url":"http://localhost:8000/Test",
            "capabilities":{"vision":false,"ignored":"true"},"models":{"m":{"vision":true}}}}});
        assert_eq!(
            find_custom_provider_identity(&cfg, "http://localhost:8000/test", None),
            None
        );
        let picked = resolve_named_custom(&cfg, "custom:lab", Some("m"))
            .unwrap()
            .unwrap();
        assert_eq!(picked.capabilities, json!({"vision":true}));
    }
    #[test]
    fn ambiguous_alias_does_not_pick_first() {
        let cfg = json!({"custom_providers":[{"name":"local one","api":"http://localhost:8181"},
            {"name":"local-one","api":"http://localhost:8182"}]});
        assert!(resolve_named_custom(&cfg, "custom:local-one", None).is_err());
    }
}
