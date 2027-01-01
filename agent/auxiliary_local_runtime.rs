//! Resolve explicitly supplied local runtime metadata. No server launch or credentials.
use super::auxiliary_openai_url::{loopback, parse_endpoint};
use serde_json::Value;

pub const LLAMACPP_ALIASES: &[&str] = &["llamacpp", "llama.cpp", "llama-cpp"];

pub fn bare_llamacpp_endpoint<'a>(
    provider: &str,
    base_url: Option<&str>,
    named_custom: bool,
    endpoint: &'a Value,
) -> Option<&'a str> {
    let alias = provider.trim().to_ascii_lowercase();
    if named_custom
        || base_url.is_some_and(|s| !s.is_empty())
        || !LLAMACPP_ALIASES.contains(&alias.as_str())
    {
        return None;
    }
    let url = endpoint["base_url"].as_str()?.trim();
    if url.contains(['?', '#']) || !loopback(&parse_endpoint(url)?.host) {
        return None;
    }
    Some(url)
}

crate::native::inputs::fields! {
    @module option_inputs;
    Endpoint {
        base_url || "",
    }
}

crate::native::inputs::normalized! {
    Endpoint {
        base_url_strip ["base_url"] trim true true => "",
    }
}
