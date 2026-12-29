//! Select a locally available provider client by endpoint and identity.
//! The transport owns its credentials. No secrets are forwarded to a proxy.
use super::auxiliary_custom_credentials::valid_endpoint;

pub struct LocalClient<'a, T> {
    pub provider: &'a str,
    pub base_url: &'a str,
    pub default_model: &'a str,
    pub client: &'a T,
}

pub fn resolve_plugin_oauth_client<'a, T>(
    provider: &str,
    model: &'a str,
    explicit_url: &str,
    configured_url: &str,
    explicit: Option<LocalClient<'a, T>>,
    pool: impl FnOnce() -> Option<LocalClient<'a, T>>,
) -> Option<(&'a T, &'a str)> {
    let chosen = explicit.or_else(pool)?;
    if chosen.provider != provider || provider.is_empty() || provider.eq_ignore_ascii_case("nous") {
        return None;
    }
    let endpoint = [explicit_url, chosen.base_url, configured_url]
        .into_iter()
        .map(str::trim)
        .find(|url| !url.is_empty())?
        .trim_end_matches('/');
    if !valid_endpoint(endpoint) || endpoint != chosen.base_url.trim_end_matches('/') {
        return None;
    }
    let model = if model.is_empty() {
        chosen.default_model
    } else {
        model
    };
    Some((
        chosen.client,
        model
            .strip_prefix(provider)
            .and_then(|m| m.strip_prefix('/'))
            .unwrap_or(model),
    ))
}
