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

pub fn prefix_deepseek_thinking_model_prefixes(value: &str) -> bool {
    [
        "deepseek-r",
        "deepseek-v4",
        "deepseek_v4",
        "deepseek-pro",
        "deepseek_pro",
        "deepseek-flash",
        "deepseek_flash",
    ]
    .iter()
    .any(|part| value.starts_with(part))
}

pub fn matches_kimi_family_exact_slugs(value: &str) -> bool {
    matches!(value, "k3")
}

pub fn prefix_kimi_family_model_prefixes(value: &str) -> bool {
    [
        "kimi-",
        "kimi_",
        "moonshot-",
        "moonshot_",
        "k1.",
        "k1-",
        "k2.",
        "k2-",
        "k25",
        "k2.5",
        "k3.",
        "k3-",
    ]
    .iter()
    .any(|part| value.starts_with(part))
}

fn model_slug(model: &str) -> String {
    model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}
pub fn model_name_is_kimi_family(model: &str) -> bool {
    let slug = model_slug(model);
    matches_kimi_family_exact_slugs(&slug) || prefix_kimi_family_model_prefixes(&slug)
}
pub fn model_name_is_deepseek_thinking(model: &str) -> bool {
    prefix_deepseek_thinking_model_prefixes(&model_slug(model))
}
pub fn is_kimi_family_endpoint(url: &str, model: &str) -> bool {
    model_name_is_kimi_family(model)
        || host(&normalize_base_url_text(url)).is_some_and(|h| {
            ["api.kimi.com", "moonshot.ai", "moonshot.cn"]
                .iter()
                .any(|d| matches_domain(h, d))
        })
}
pub fn is_deepseek_anthropic_endpoint(url: &str) -> bool {
    let normalized = normalize_base_url_text(url);
    host(&normalized).is_some_and(|h| matches_domain(h, "api.deepseek.com"))
        && normalized
            .split(['?', '#'])
            .next()
            .is_some_and(|p| p.contains("/anthropic"))
}

crate::native::inputs::selectors! {
    @module membership;
    Normalized {
        anthropic_com ["anthropic.com"],
        azure_com ["azure.com"],
    }
}
