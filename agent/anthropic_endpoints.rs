//! Passive endpoint classification. No routing, HTTP, or credential handling.
pub fn normalize_base_url_text(url: &str) -> String {
    url.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn host(url: &str) -> Option<&str> {
    if url.contains(char::is_whitespace) || url.contains('\\') {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let name = authority.strip_suffix(":443").unwrap_or(authority);
    (!name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.')))
    .then_some(name)
}
fn matches_domain(name: &str, domain: &str) -> bool {
    name == domain
        || name
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}
pub fn is_native_anthropic_host(url: &str) -> bool {
    url.trim().is_empty() || host(&normalize_base_url_text(url)) == Some("api.anthropic.com")
}
pub fn is_third_party_anthropic_endpoint(url: &str) -> bool {
    !is_native_anthropic_host(url)
}
pub fn is_azure_anthropic_endpoint(url: &str) -> bool {
    let base = normalize_base_url_text(url);
    let Some(h) = host(&base) else { return false };
    ["services.ai.azure.com", "openai.azure.com"]
        .iter()
        .any(|d| matches_domain(h, d))
        && base
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .contains("/anthropic")
}
pub fn is_bedrock_runtime_endpoint(url: &str) -> bool {
    let base = normalize_base_url_text(url);
    host(&base).is_some_and(|h| {
        h.split('.').any(|s| s.starts_with("bedrock-runtime"))
            && (matches_domain(h, "amazonaws.com") || matches_domain(h, "amazonaws.com.cn"))
    })
}
pub fn is_vertex_ai_endpoint(url: &str) -> bool {
    let base = normalize_base_url_text(url);
    host(&base).is_some_and(|h| {
        h == "aiplatform.googleapis.com" || h.ends_with("-aiplatform.googleapis.com")
    })
}
pub fn is_claude_platform_endpoint(url: &str) -> bool {
    is_azure_anthropic_endpoint(url)
        || is_bedrock_runtime_endpoint(url)
        || is_vertex_ai_endpoint(url)
}
