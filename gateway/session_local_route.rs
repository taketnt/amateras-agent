//! Model routing from an explicit configuration snapshot. No trial or remote discovery.
use super::session_controls::{denied, invalid, ControlResult};
use serde_json::{json, Value};

pub fn supported_provider(name: &str) -> bool {
    matches!(
        name,
        "anthropic"
            | "azure-foundry"
            | "bedrock"
            | "custom"
            | "openai-codex"
            | "openrouter"
            | "vertex"
    )
}
fn field<'a>(p: &'a Value, key: &str) -> Option<&'a str> {
    p.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
fn custom<'a>(config: &'a Value, name: &str) -> Option<&'a Value> {
    let entries = &config["custom_providers"];
    let mut matched = entries
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| field(x, "name") == Some(name));
    let first = entries.get(name).or_else(|| matched.next())?;
    if matched.next().is_some() {
        None
    } else {
        Some(first)
    }
}
pub fn entry_default_model(params: &Value, config: &Value) -> String {
    if params.get("model").is_some() {
        return String::new();
    }
    field(params, "provider")
        .and_then(|name| custom(config, name))
        .and_then(|entry| field(entry, "model"))
        .unwrap_or_default()
        .into()
}
pub fn resolve_launch_route(params: &Value, config: &Value) -> ControlResult {
    if !params.is_object() {
        return Err(invalid());
    }
    if params.get("api_key").is_some() {
        return Err(denied());
    }
    let provider = field(params, "provider").filter(|s| *s != "auto");
    let allowed = |name: &str| supported_provider(name) || custom(config, name).is_some();
    if provider.is_some_and(|s| !allowed(s)) {
        return Err(denied());
    }
    let Some(model) = field(params, "model") else {
        return Ok(params.clone());
    };
    if params.get("base_url").is_some() {
        return Ok(params.clone());
    }
    let alias = config["model_aliases"].get(model);
    let model = alias
        .and_then(|v| v.as_str().or_else(|| field(v, "model")))
        .unwrap_or(model);
    let split = model
        .split_once('/')
        .filter(|(prefix, id)| allowed(prefix) && !id.trim().is_empty());
    let explicit = provider.or_else(|| alias.and_then(|v| field(v, "provider")));
    let selected = explicit.or_else(|| split.map(|(name, _)| name));
    if selected.is_some_and(|name| !allowed(name)) {
        return Err(denied());
    }
    let resolved = split
        .filter(|(name, _)| Some(*name) == selected)
        .map(|(_, v)| v)
        .unwrap_or(model);
    if resolved.trim().is_empty() {
        return Err(invalid());
    }
    let mut out = params.clone();
    out["model"] = json!(resolved);
    if let Some(provider) = selected {
        out["provider"] = json!(provider);
        if let Some(url) = custom(config, provider).and_then(|c| field(c, "base_url")) {
            if url.contains('@') || url.contains('?') || url.contains('#') {
                return Err(denied());
            }
            out["base_url"] = json!(url);
        }
    }
    Ok(out)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        providers,
        custom_providers,
    }
    ModelCfg {
        provider,
    }
}

crate::native::inputs::fields! {
    Params {
        model,
        provider,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        api_url,
        is_user_defined,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        provider || "",
    }
}

crate::native::inputs::required! {
    Catalog {
        providers,
    }
    Peer {
        slug,
    }
    Row {
        slug,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        base_url ["base_url"],
        model ["model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        custom_providers,
        model,
        providers,
    }
}

crate::native::inputs::assign! {
    Resolved {
        set_base_url ["base_url"],
        set_provider ["provider"],
    }
}

crate::native::inputs::checks! {
    Row {
        has_is_user_defined ["is_user_defined"] truthy,
    }
}
