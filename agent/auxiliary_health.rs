//! Quarantine keys are scoped to the profile and, for custom routes, endpoint.
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct HealthKey {
    pub home: PathBuf,
    pub label: String,
    pub endpoint: Option<String>,
    pub model: Option<String>,
}

pub fn custom_health_base_url<'a>(
    label: &str,
    explicit: &'a str,
    local: &'a str,
    named: Option<&'a str>,
) -> &'a str {
    let explicit = explicit.trim();
    let default = match label {
        "local/custom" | "custom" | "local" => local,
        _ if label.starts_with("custom:") || named.is_some() => named.unwrap_or(""),
        _ => return "",
    };
    if explicit.is_empty() {
        default.trim()
    } else {
        explicit
    }
}

pub fn normalize_route_base_url(raw: &str) -> String {
    let url = raw
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if host.is_empty() {
        return String::new();
    }
    let mut result = if scheme.is_empty() {
        host
    } else {
        format!("{}://{host}", scheme.to_ascii_lowercase())
    };
    if !path.is_empty() {
        result.push('/');
        result.push_str(path);
    }
    result
}

pub fn unhealthy_cache_key(
    home: &Path,
    provider: &str,
    model: &str,
    explicit: &str,
    local: &str,
    named: Option<&str>,
) -> HealthKey {
    let label = provider.trim().to_ascii_lowercase();
    let url = normalize_route_base_url(custom_health_base_url(&label, explicit, local, named));
    let model = model.trim().to_ascii_lowercase();
    let name = model.strip_prefix(&format!("{label}/")).unwrap_or(&model);
    let endpoint = (!url.is_empty()).then_some(url);
    HealthKey {
        home: home.to_owned(),
        label: if endpoint.is_some() {
            "custom-endpoint".into()
        } else {
            label
        },
        endpoint,
        model: (!name.is_empty()).then(|| name.to_owned()),
    }
}

pub fn fallback_candidate_quarantine_ttl(reason: &str) -> Option<Duration> {
    matches!(
        reason,
        "rate limit"
            | "connection error"
            | "invalid provider response"
            | "provider overloaded"
            | "server error"
    )
    .then_some(Duration::from_secs(60))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
    }
}

pub const TRANSIENT_CANDIDATE_QUARANTINE_SECONDS: f64 = 60.0;

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim true true => "",
    }
}
