//! Offline backend endpoint and protocol selection. No token providers or probes.
use super::providers::get_provider;
use serde_json::Value;
use std::net::IpAddr;

#[allow(clippy::nonminimal_bool)]
pub fn validate_endpoint(provider: &str, url: &str) -> Result<(), &'static str> {
    if url.contains(['@', '?', '#', '\\', '%', '$'])
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("endpoint must not embed credentials, templates or query parameters");
    }
    let (scheme, rest) = url.split_once("://").ok_or("missing URL scheme")?;
    let authority = rest.split('/').next().unwrap_or("");
    let (host, tail) = if let Some(ip) = authority.strip_prefix('[') {
        let (host, tail) = ip.split_once(']').ok_or("invalid IPv6 endpoint")?;
        host.parse::<std::net::Ipv6Addr>()
            .map_err(|_| "invalid IPv6 endpoint")?;
        (host, tail)
    } else {
        let (host, tail) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
        if host.split('.').any(|part| {
            part.is_empty()
                || part.starts_with('-')
                || part.ends_with('-')
                || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }) {
            return Err("invalid endpoint host");
        }
        (host, tail)
    };
    let port = if tail.is_empty() {
        None
    } else {
        let port = tail
            .strip_prefix(':')
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|n| *n != 0)
            .ok_or("invalid endpoint port")?;
        Some(port)
    };
    let lower = host.to_ascii_lowercase();
    let host = lower.as_str();
    let local = host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if !scheme.eq_ignore_ascii_case("https")
        && !(provider == "custom" && local && scheme.eq_ignore_ascii_case("http"))
    {
        return Err("TLS required outside local endpoints");
    }
    if provider != "custom" && port.is_some_and(|p| p != 443) {
        return Err("unexpected provider port");
    }
    let allowed = match provider {
        "custom" => !["nousresearch.com", "nous.cloud", "nous.ai", "nous.chat"]
            .iter()
            .any(|&s| host == s || host.ends_with(&format!(".{s}"))),
        "openrouter" => host == "openrouter.ai",
        "anthropic" => host == "api.anthropic.com",
        "openai-codex" => url.trim_end_matches('/') == "https://chatgpt.com/backend-api/codex",
        "azure-foundry" => [
            ".services.ai.azure.com",
            ".openai.azure.com",
            ".cognitiveservices.azure.com",
            ".models.ai.azure.com",
        ]
        .iter()
        .any(|s| host.ends_with(*s)),
        "vertex" => {
            host == "aiplatform.googleapis.com" || host.ends_with("-aiplatform.googleapis.com")
        }
        "bedrock" => host.starts_with("bedrock-runtime.") && host.ends_with(".amazonaws.com"),
        _ => false,
    };
    if !allowed {
        return Err("provider and endpoint do not match");
    }
    Ok(())
}

pub fn backend_endpoint(
    provider: &str,
    configured: Option<&str>,
    config: &Value,
    mode: &str,
) -> Result<String, &'static str> {
    let profile = get_provider(provider).map_err(|_| "provider unavailable")?;
    let mut url = if provider == "bedrock" {
        let region = config["bedrock"]["region"]
            .as_str()
            .unwrap_or("us-east-1")
            .trim();
        if region.is_empty()
            || !region
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err("invalid AWS region");
        }
        format!("https://bedrock-runtime.{region}.amazonaws.com")
    } else {
        configured
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| profile.as_mapping()["base_url"].as_str())
            .unwrap_or("")
            .trim_end_matches('/')
            .to_string()
    };
    validate_endpoint(provider, &url)?;
    if mode == "anthropic_messages" && url.ends_with("/v1") {
        url.truncate(url.len() - 3);
    }
    Ok(url)
}

pub fn preview_base_url(requested: &str, model: &str, config: &Value) -> Option<String> {
    super::runtime_provider::resolve_runtime_provider(config, Some(requested), None, Some(model))
        .ok()
        .map(|route| route.base_url)
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        api_mode,
        auth_mode,
        entra,
        default,
        base_url,
        provider,
        api_key,
        api,
        openai_runtime,
    }
    Cfg {
        model,
    }
    Config {
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        api_mode,
        model || "",
    }
    State {
        base_url,
        inference_base_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        default_field ["default"] || "",
        openai_runtime || "",
    }
}

crate::native::inputs::required! {
    Entry {
        base_url,
    }
    ModelCfg {
        entra,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    State {
        inference_base_url_or_base_url ["inference_base_url", "base_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
    CfgEntra {
        scope || "",
    }
    Config {
        model,
    }
    Creds {
        args || [],
        base_url => "",
        command => "",
        source => "process",
    }
    ModelCfg {
        api,
        api_mode,
        base_url,
        entra,
        provider,
    }
}

crate::native::inputs::assign! {
    Runtime {
        set_guardrail_config ["guardrail_config"],
    }
}

crate::native::inputs::normalized! {
    CfgEntra {
        scope_strip ["scope"] trim true true => "",
    }
    ModelCfg {
        default_field_strip ["default"] trim false true => "",
        openai_runtime_strip_lower ["openai_runtime"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_ownership() {
        assert!(validate_endpoint("openrouter", "https://openrouter.ai.invalid/v1").is_err());
        assert!(validate_endpoint("custom", "https://foo@example.test/v1").is_err());
        assert!(validate_endpoint("custom", "http://[::1]:2000/v1").is_ok());
        assert!(validate_endpoint("custom", "http://example.test/v1").is_err());
    }
}
