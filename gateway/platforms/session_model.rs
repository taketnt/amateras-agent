//! Read-only model settings. No provider probes or environment access.
use crate::{
    gateway::{
        run_config_loaders::Channel, session_identity::RoutingIdentity, session_state::SessionState,
    },
    providers::{base::catalog_ids, Registry},
};
use serde_json::Value;
use std::path::Path;
pub struct SessionModelSettings {
    pub session_key: String,
    pub model: String,
    pub provider: String,
    pub base_url: String,
}
pub struct SessionModelPickerProvider {
    pub slug: String,
    pub name: String,
    pub models: Vec<String>,
    pub total_models: usize,
    pub is_current: bool,
}
pub fn display_base_url(value: &str) -> String {
    fn parse(value: &str) -> Option<String> {
        let value = value.trim().split(['?', '#']).next()?;
        let (scheme, rest) = value.split_once("://")?;
        if !matches!(scheme, "http" | "https")
            || rest.contains('\\')
            || rest.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return None;
        }
        let split = rest.find('/').unwrap_or(rest.len());
        let net = rest[..split].rsplit('@').next()?;
        if net.starts_with('[') {
            let (addr, tail) = net.strip_prefix('[')?.split_once(']')?;
            addr.parse::<std::net::Ipv6Addr>().ok()?;
            if !tail.is_empty() {
                tail.strip_prefix(':')?.parse::<u16>().ok()?;
            }
        } else {
            let mut parts = net.split(':');
            let host = parts.next()?;
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_'))
            {
                return None;
            }
            if let Some(port) = parts.next() {
                port.parse::<u16>().ok()?;
            }
            if parts.next().is_some() {
                return None;
            }
        }
        Some(format!("{scheme}://{net}{}", &rest[split..]))
    }
    parse(value).unwrap_or_default()
}
fn first<'a>(values: &[&'a Value], default: &'a str) -> &'a str {
    values
        .iter()
        .filter_map(|v| v.as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or(default)
}
pub fn get_session_model_settings(
    id: &RoutingIdentity,
    key: &str,
    registry: &Registry,
    cfg: &Value,
    channel: &Channel<'_>,
    state: &SessionState,
    stored: Option<&Value>,
) -> Option<SessionModelSettings> {
    if key.is_empty()
        || Path::new(registry.bound_registry_key().0) != id.runtime_home
        || (id.multiplexed
            && crate::session_keys::profile_from_session_key(key)
                != Some(id.runtime_profile.as_str()))
    {
        return None;
    }
    let local = state
        .conversation
        .model_override
        .as_ref()
        .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
        .or(stored)
        .unwrap_or(&Value::Null);
    let room = channel.channel_override();
    let model = &cfg["model"];
    let provider = first(
        &[&local["provider"], &room["provider"], &model["provider"]],
        "openrouter",
    );
    registry.get_provider_profile(provider)?;
    Some(SessionModelSettings {
        session_key: key.into(),
        provider: provider.into(),
        model: first(
            &[
                &local["model"],
                &room["model"],
                &model["default"],
                &model["model"],
                model,
            ],
            "",
        )
        .into(),
        base_url: display_base_url(first(&[&local["base_url"], &model["base_url"]], "")),
    })
}
pub fn list_session_model_picker_providers(
    settings: &SessionModelSettings,
    registry: &Registry,
    cfg: &Value,
    catalogs: &Value,
    max_models: Option<usize>,
) -> Vec<SessionModelPickerProvider> {
    let excluded = cfg["model_catalog"]["excluded_providers"].as_array();
    let current = registry
        .get_provider_profile(&settings.provider)
        .map(|p| p.name());
    registry
        .list_providers()
        .into_iter()
        .filter_map(|p| {
            let slug = p.name();
            if excluded.is_some_and(|names| names.iter().any(|n| n == slug)) {
                return None;
            }
            let profile = p.as_mapping();
            let mut models = catalog_ids(&catalogs[slug])
                .or_else(|| catalog_ids(&profile["models"]))
                .unwrap_or_default();
            let total_models = models.len();
            if let Some(max) = max_models {
                models.truncate(max)
            }
            Some(SessionModelPickerProvider {
                slug: slug.into(),
                name: first(&[&profile["display_name"], &profile["label"]], slug).into(),
                models,
                total_models,
                is_current: current == Some(slug),
            })
        })
        .collect()
}

crate::hermes_cli::config::readers! {
    Cfg {
        model,
        model_catalog,
        providers,
    }
    ModelCfg {
        default,
        model,
        provider,
        base_url,
    }
    CatalogCfg {
        excluded_providers,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        model || {},
    }
    ModelCfg {
        base_url || "",
        model || "",
        provider || "openrouter",
    }
}

crate::native::inputs::required! {
    Defaults {
        model,
        provider,
    }
    Row {
        is_current,
        models,
        name,
        slug,
        total_models,
    }
    Settings {
        base_url,
        model,
        provider,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    CatalogCfg {
        excluded_providers,
    }
    Cfg {
        model_catalog,
        providers,
    }
}
