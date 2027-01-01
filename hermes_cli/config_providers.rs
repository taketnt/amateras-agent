//! Non-secret route metadata for configured providers. No discovery, key lookup or client creation.
use super::route_identity::normalize_route_base_url;
use crate::agent::header_merge::merge_headers_ci;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

pub const ENDPOINT_ADDRESS_FIELDS: [&str; 4] = ["base_url", "url", "api", "baseUrl"];

fn clean(v: &Value) -> &str {
    v.as_str().unwrap_or("").trim()
}

fn supported(name: &str) -> bool {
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

pub fn canonical_api_mode(s: &str) -> String {
    match s.trim().to_ascii_lowercase().as_str() {
        "openai" | "openai_chat" | "openai-chat" | "chat-completions" | "chatcompletions" => {
            "chat_completions"
        }
        "responses" | "openai_responses" | "openai-responses" => "codex_responses",
        "anthropic" | "anthropic-messages" | "messages" => "anthropic_messages",
        "bedrock" | "bedrock-converse" => "bedrock_converse",
        _ => s.trim(),
    }
    .into()
}

pub fn coerce_provider_id(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => String::new(),
    }
}

pub fn stringify_provider_map(providers: &Value) -> Value {
    Value::Object(
        providers
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| !key.trim().is_empty())
            .map(|(k, v)| (k.trim().to_string(), v.clone()))
            .collect(),
    )
}

pub fn find_provider_entry<'a>(providers: &'a Value, key: &str) -> Option<(&'a str, &'a Value)> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let map = providers.as_object()?;
    map.iter()
        .filter(|(k, v)| k.trim() == key && v.is_object())
        .min_by_key(|(k, _)| k.as_str() != key)
        .map(|(k, v)| (k.as_str(), v))
}

fn boolish(value: &Value) -> Option<bool> {
    value
        .as_bool()
        .or_else(|| match clean(value).to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" | "1" => Some(true),
            "false" | "off" | "no" | "0" => Some(false),
            _ => None,
        })
}

pub fn is_provider_enabled(entry: &Value) -> bool {
    entry.get("enabled").is_none_or(|v| {
        boolish(v).unwrap_or_else(|| match v {
            Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
            Value::Array(a) => !a.is_empty(),
            Value::Object(m) => !m.is_empty(),
            Value::String(_) => true,
            _ => false,
        })
    })
}

fn endpoint_allowed(url: &str) -> bool {
    if url.contains(['?', '#', '\\', '@', '%', '{', '}'])
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let normalized = normalize_route_base_url(url);
    let Some((scheme, rest)) = normalized.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let (host, suffix) = if let Some(ip) = authority.strip_prefix('[') {
        let Some((ip, suffix)) = ip.split_once(']') else {
            return false;
        };
        if ip.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        (ip, suffix)
    } else {
        let (h, suffix) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
        if h.split('.')
            .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return false;
        }
        (h, suffix)
    };
    if !suffix.is_empty()
        && suffix
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .is_none_or(|p| p == 0)
    {
        return false;
    }
    if host.contains("nousresearch") || host == "nous.chat" || host.ends_with(".nous.chat") {
        return false;
    }
    scheme == "https" || (scheme == "http" && matches!(host, "localhost" | "127.0.0.1" | "::1"))
}

fn normalize_models(models: &Value) -> (Value, bool) {
    let mut out = Map::new();
    let discovered = models["__discovered_model_catalog__"] == true;
    let mut add = |id: &str, data: &Value| {
        if id.is_empty()
            || matches!(
                id,
                "__discovered_model_catalog__" | "__explicit_model_allowlist__"
            )
        {
            return;
        }
        let mut meta = Map::new();
        for (key, v) in data.as_object().into_iter().flatten() {
            if v.is_boolean()
                || (matches!(
                    key.as_str(),
                    "context_length" | "max_tokens" | "max_output_tokens"
                ) && positive(v).is_some())
            {
                meta.insert(key.clone(), v.clone());
            }
        }
        out.insert(id.to_owned(), Value::Object(meta));
    };
    for (id, data) in models.as_object().into_iter().flatten() {
        add(id, data);
    }
    for entry in models.as_array().into_iter().flatten() {
        let id = [entry, &entry["id"], &entry["name"]]
            .into_iter()
            .map(clean)
            .find(|s| !s.is_empty())
            .unwrap_or("");
        add(id, entry);
    }
    (Value::Object(out), discovered)
}

pub fn normalize_extra_headers(headers: &Value) -> Value {
    let mut safe = json!({});
    for (k, v) in headers.as_object().into_iter().flatten() {
        if !matches!(
            k.to_ascii_lowercase().as_str(),
            "accept"
                | "user-agent"
                | "x-title"
                | "x-client-name"
                | "anthropic-version"
                | "anthropic-beta"
        ) {
            continue;
        }
        if let Some(s) = v.as_str().filter(|s| !s.chars().any(char::is_control)) {
            safe[k] = json!(s);
        }
    }
    merge_headers_ci(&[safe])
}

pub fn normalize_custom_provider_entry(raw: &Value, key: &str) -> Option<Value> {
    let key = key.trim();
    if !raw.is_object() || !is_provider_enabled(raw) {
        return None;
    }
    let declared = clean(&raw["provider"]).to_ascii_lowercase();
    if !declared.is_empty() && !supported(&declared) {
        return None;
    }
    if !key.is_empty()
        && !supported(&key.to_ascii_lowercase())
        && declared != "custom"
        && !key.starts_with("custom:")
    {
        return None;
    }
    let mut name = coerce_provider_id(&raw["name"]);
    if name.is_empty() {
        name = key.into();
    }
    if name.is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    let field = |fields: &[&str]| {
        fields
            .iter()
            .map(|k| clean(&raw[*k]))
            .find(|s| !s.is_empty())
            .unwrap_or("")
    };
    let base = ["base_url", "baseUrl", "url", "api"]
        .iter()
        .map(|k| clean(&raw[*k]))
        .find(|s| endpoint_allowed(s))?;
    let mut out = json!({"name":name,"base_url":base});
    if !key.is_empty() {
        out["provider_key"] = json!(key);
    }
    let mode = canonical_api_mode(field(&["api_mode", "apiMode", "transport"]));
    if !mode.is_empty() {
        if !matches!(
            mode.as_str(),
            "anthropic_messages" | "chat_completions" | "codex_responses" | "bedrock_converse"
        ) {
            return None;
        }
        out["api_mode"] = json!(mode);
    }
    let model = field(&["model", "default_model", "defaultModel"]);
    if !model.is_empty() {
        out["model"] = json!(model);
    }
    let catalog = clean(&raw["catalog_provider"]);
    if supported(catalog) {
        out["catalog_provider"] = json!(catalog);
    }
    let (models, discovered) = normalize_models(&raw["models"]);
    if models != json!({}) {
        out["models"] = models;
    }
    if discovered || raw["models_discovered"] == true {
        out["models_discovered"] = json!(true);
    }
    if let Some(ctx) = raw
        .get("context_length")
        .or_else(|| raw.get("contextLength"))
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
    {
        out["context_length"] = json!(ctx);
    }
    if let Some(delay) = raw
        .get("rate_limit_delay")
        .or_else(|| raw.get("rateLimitDelay"))
        .filter(|n| n.as_f64().is_some_and(|v| v >= 0.0))
    {
        out["rate_limit_delay"] = delay.clone();
    }
    if let Some(caps) = raw["capabilities"].as_object() {
        out["capabilities"] = Value::Object(
            caps.iter()
                .filter(|(_, v)| v.is_boolean())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
    }
    let headers = normalize_extra_headers(&raw["extra_headers"]);
    if headers != json!({}) {
        out["extra_headers"] = headers;
    }
    let affinity = field(&["session_affinity_header", "sessionAffinityHeader"]);
    if matches!(
        affinity.to_ascii_lowercase().as_str(),
        "x-session-id" | "x-session-affinity" | "x-request-id"
    ) {
        out["session_affinity_header"] = json!(affinity);
    }
    let ca = clean(&raw["ssl_ca_cert"]);
    if !ca.is_empty() {
        out["ssl_ca_cert"] = json!(ca);
    }
    if !raw["ssl_verify"].is_null() {
        if boolish(&raw["ssl_verify"]) != Some(true) {
            return None;
        }
        out["ssl_verify"] = json!(true);
    }
    Some(out)
}

pub fn providers_dict_to_custom_providers(providers: &Value) -> Vec<Value> {
    providers
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, v)| normalize_custom_provider_entry(v, key))
        .collect()
}

pub fn get_compatible_custom_providers(config: &Value) -> Vec<Value> {
    let legacy = config["custom_providers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| normalize_custom_provider_entry(v, ""));
    let mut seen = BTreeSet::new();
    let mut keys = BTreeSet::new();
    legacy
        .chain(providers_dict_to_custom_providers(&config["providers"]))
        .filter(|v| {
            let key = clean(&v["provider_key"]).to_lowercase();
            if !key.is_empty() && keys.contains(&key) {
                return false;
            }
            let pair = (
                clean(&v["name"]).to_lowercase(),
                clean(&v["base_url"]).trim_end_matches('/').to_lowercase(),
                clean(&v["model"]).to_lowercase(),
            );
            if !seen.insert(pair) {
                return false;
            }
            if !key.is_empty() {
                keys.insert(key);
            }
            true
        })
        .collect()
}

fn routes(config: &Value, base_url: &str) -> Vec<Value> {
    if !endpoint_allowed(base_url) {
        return vec![];
    }
    let target = normalize_route_base_url(base_url);
    get_compatible_custom_providers(config)
        .into_iter()
        .filter(|entry| normalize_route_base_url(clean(&entry["base_url"])) == target)
        .collect()
}

fn positive(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| clean(v).parse().ok())
        .filter(|n| *n > 0)
}

pub fn get_custom_provider_context_length(
    model: &str,
    base_url: &str,
    config: &Value,
) -> Option<u64> {
    if model.is_empty() {
        return None;
    }
    let entries = routes(config, base_url);
    entries
        .iter()
        .find_map(|v| positive(&v["models"][model]["context_length"]))
        .or_else(|| entries.iter().find_map(|v| positive(&v["context_length"])))
}

pub fn get_custom_provider_model_capability(
    model: &str,
    base_url: &str,
    capability: &str,
    config: &Value,
) -> Option<bool> {
    if model.is_empty() || capability.is_empty() {
        return None;
    }
    routes(config, base_url)
        .iter()
        .find_map(|v| v["models"][model][capability].as_bool())
}

pub fn get_custom_provider_api_mode(base_url: &str, config: &Value) -> String {
    routes(config, base_url)
        .iter()
        .find_map(|v| v["api_mode"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn get_custom_provider_session_affinity_header(base_url: &str, config: &Value) -> String {
    routes(config, base_url)
        .iter()
        .find_map(|v| v["session_affinity_header"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn get_custom_provider_tls_settings(base_url: &str, config: &Value) -> Value {
    let mut out = json!({});
    if let Some(v) = routes(config, base_url).first() {
        for key in ["ssl_verify", "ssl_ca_cert"] {
            if let Some(val) = v.get(key) {
                out[key] = val.clone();
            }
        }
    }
    out
}

pub fn get_custom_provider_extra_headers(base_url: &str, config: &Value, provider: &str) -> Value {
    let wanted = provider.trim().to_lowercase().replace(' ', "-");
    let mut entries = routes(config, base_url).into_iter().filter(|v| {
        wanted.is_empty()
            || wanted == "custom"
            || ["name", "provider_key"]
                .iter()
                .any(|k| clean(&v[*k]).to_lowercase().replace(' ', "-") == wanted)
    });
    let Some(v) = entries.next() else {
        return json!({});
    };
    if entries.next().is_some() {
        return json!({});
    }
    normalize_extra_headers(&v["extra_headers"])
}

crate::hermes_cli::config::readers! {
    Config {
        custom_providers,
        providers,
    }
    ModelCfg {
        context_length,
    }
    ProviderCfg {
        enabled => true,
    }
}

pub fn lookup_camel_aliases(key: &str) -> Option<&'static str> {
    match key {
        "apiKey" => Some("api_key"),
        "baseUrl" => Some("base_url"),
        "apiMode" => Some("api_mode"),
        "keyEnv" | "apiKeyEnv" => Some("key_env"),
        "defaultModel" => Some("default_model"),
        "contextLength" => Some("context_length"),
        "rateLimitDelay" => Some("rate_limit_delay"),
        "sessionAffinityHeader" => Some("session_affinity_header"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        capabilities,
        context_length,
        extra_body,
        models,
        models_discovered,
        name,
        ssl_ca_cert,
        ssl_verify,
    }
    Item {
        id,
        name,
    }
}

crate::native::inputs::required! {
    Entry {
        extra_body,
    }
    Normalized {
        api_mode,
        base_url,
        model,
    }
    Tls {
        ssl_ca_cert,
        ssl_verify,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        key_env ["key_env"],
    }
    Normalized {
        api_mode ["api_mode"],
        model ["model"],
    }
    Tls {
        ssl_verify ["ssl_verify"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        custom_providers,
        providers,
    }
    Entry {
        key_env,
    }
    ModelCfg {
        context_length,
    }
    ProviderCfg {
        enabled => true,
    }
    Tls {
        ssl_ca_cert,
    }
}

crate::native::inputs::assign! {
    ClientKwargs {
        set_ssl_ca_cert ["ssl_ca_cert"],
        set_ssl_verify ["ssl_verify"],
    }
    Entry {
        set_key_env ["key_env"],
    }
    Normalized {
        set_extra_body ["extra_body"],
        set_models_discovered ["models_discovered"] => true,
        set_provider_key ["provider_key"],
        set_ssl_verify ["ssl_verify"],
    }
    Out {
        set_ssl_ca_cert ["ssl_ca_cert"],
        set_ssl_verify ["ssl_verify"],
    }
    ProviderEntry {
        set_default_model ["default_model"],
        set_transport ["transport"],
    }
}

crate::native::inputs::checks! {
    Entry {
        models_discovered_is_true ["models_discovered"] eq => true,
    }
    Tls {
        has_ssl_ca_cert ["ssl_ca_cert"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_precedence_and_route_identity() {
        let cfg = json!({"providers":{"custom":{"baseUrl":"https://EXAMPLE.org:443/v1/",
            "contextLength":16384,"apiMode":"messages","models":[{"id":"m","context_length":"4096","vision":false}]}}});
        let url = "https://example.org/v1";
        assert_eq!(
            get_custom_provider_context_length("m", url, &cfg),
            Some(4096)
        );
        assert_eq!(
            get_custom_provider_context_length("z", url, &cfg),
            Some(16384)
        );
        assert_eq!(
            get_custom_provider_model_capability("m", url, "vision", &cfg),
            Some(false)
        );
        assert_eq!(
            get_custom_provider_api_mode(url, &cfg),
            "anthropic_messages"
        );
    }

    #[test]
    fn no_credentials_or_disabled_endpoints() {
        let cfg = json!({"custom_providers":[
            {"name":"one","api":"http://localhost:8080","api_key":"private","extra_headers":{"Authorization":"private","X-Title":"ok"}},
            {"name":"two","api":"http://localhost:8080","enabled":"off"},
            {"name":"three","api":"https://example.org","ssl_verify":false}
        ]});
        let list = get_compatible_custom_providers(&cfg);
        assert_eq!(list.len(), 1);
        assert!(!list[0].to_string().contains("private"));
        assert_eq!(
            get_custom_provider_extra_headers("http://localhost:8080", &cfg, "one"),
            json!({"X-Title":"ok"})
        );
        assert!(!endpoint_allowed("https://user:pass@example.org"));
        assert!(!endpoint_allowed("https://[::1/v1"));
    }
}
