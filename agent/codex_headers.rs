//! Offline endpoint checks and non-secret identity labels only.
use serde_json::{json, Value};
pub fn is_official_codex_base_url(base_url: &str) -> bool {
    if base_url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    let Some((scheme, rest)) = base_url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let Some((authority, path)) = rest.split_once('/') else {
        return false;
    };
    if !matches!(
        authority.to_ascii_lowercase().as_str(),
        "chatgpt.com" | "chatgpt.com:443"
    ) {
        return false;
    }
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    (path == "backend-api/codex" || path.starts_with("backend-api/codex/"))
        && !path.contains('%')
        && !path.split('/').any(|p| matches!(p, "." | ".."))
}
pub fn required_codex_headers(base_url: &str) -> Option<Value> {
    is_official_codex_base_url(base_url).then(|| {
        json!({
            "User-Agent":concat!("AmaterasAgent/",env!("CARGO_PKG_VERSION")),
            "originator":"amateras-agent"
        })
    })
}

crate::hermes_cli::config::readers! {
    LoadConfigReadonly {
        agent_codex_request_compression ["agent", "codex_request_compression"] => true,
    }
}
