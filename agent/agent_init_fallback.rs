use super::auxiliary_custom_credentials::valid_endpoint;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct FallbackEntry<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub base_url: Option<&'a str>,
    pub api_mode: Option<&'a str>,
}

pub fn fallback_entries(config: &Value) -> Vec<FallbackEntry<'_>> {
    let rows = config
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(config));
    rows.iter()
        .filter_map(|row| {
            let provider = row["provider"].as_str()?.trim();
            let model = row["model"].as_str()?.trim();
            if provider.is_empty() || model.is_empty() {
                return None;
            }
            Some(FallbackEntry {
                provider,
                model,
                base_url: row["base_url"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
                api_mode: row["api_mode"].as_str().filter(|s| !s.is_empty()),
            })
        })
        .collect()
}

pub struct InitFallbackPick<T> {
    pub client: Option<T>,
    pub index: Option<usize>,
    pub refused: Vec<(String, &'static str)>,
}

pub fn walk_init_fallback_chain<T>(
    config: &Value,
    allowed: impl Fn(&str) -> bool,
    mut resolve: impl FnMut(&FallbackEntry<'_>) -> Option<T>,
) -> InitFallbackPick<T> {
    let mut refused = Vec::new();
    for (index, entry) in fallback_entries(config).iter().enumerate() {
        if entry.provider.eq_ignore_ascii_case("nous")
            || !allowed(entry.provider)
            || entry.base_url.is_some_and(|s| !valid_endpoint(s))
        {
            refused.push((entry.provider.into(), "route unavailable"));
            continue;
        }
        if let Some(client) = resolve(entry) {
            return InitFallbackPick {
                client: Some(client),
                index: Some(index),
                refused,
            };
        }
        refused.push((entry.provider.into(), "no usable credentials"));
    }
    InitFallbackPick {
        client: None,
        index: None,
        refused,
    }
}

pub fn bind_init_fallback_runtime(
    runtime: &mut Value,
    entry: &FallbackEntry<'_>,
    resolved_model: &str,
    endpoint: &str,
    mode: &str,
) -> bool {
    if !runtime.is_object()
        || !valid_endpoint(endpoint)
        || entry.provider.eq_ignore_ascii_case("nous")
        || entry
            .base_url
            .is_some_and(|url| url.trim_end_matches('/') != endpoint.trim_end_matches('/'))
    {
        return false;
    }
    let map = runtime.as_object_mut().expect("validated runtime object");
    for key in [
        "_transport_cache",
        "_credential_pool",
        "_credential_pool_entry_id",
        "api_key",
        "default_headers",
        "extra_headers",
        "client",
    ] {
        map.remove(key);
    }
    runtime["provider"] = entry.provider.into();
    runtime["requested_provider"] = entry.provider.into();
    runtime["model"] = if resolved_model.is_empty() {
        entry.model
    } else {
        resolved_model
    }
    .into();
    runtime["base_url"] = endpoint.into();
    runtime["api_mode"] = entry.api_mode.unwrap_or(mode).into();
    runtime["_fallback_activated"] = true.into();
    true
}

crate::native::inputs::required! {
    Fb {
        model,
        provider,
    }
}

crate::native::inputs::normalized! {
    Fb {
        base_url_strip ["base_url"] trim true true => "",
    }
}
