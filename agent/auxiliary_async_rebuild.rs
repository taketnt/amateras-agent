//! Async client rebuilds only carry explicitly configured, non-secret transport settings.
use std::collections::BTreeMap;

pub fn configured_default_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .iter()
        .filter(|(key, value)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "accept"
                    | "accept-language"
                    | "content-type"
                    | "user-agent"
                    | "openai-beta"
                    | "anthropic-version"
                    | "anthropic-beta"
            ) && !value.chars().any(char::is_control)
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The async host binds its own local authentication independently.
pub async fn rebuild<T, E, F>(
    headers: &BTreeMap<String, String>,
    build: impl FnOnce(BTreeMap<String, String>) -> F,
) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    build(configured_default_headers(headers)).await
}
