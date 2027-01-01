//! Local, interactive Gateway setup. No service or adapter is started here.
use super::{
    catalog_platform_listing::CatalogPlatform,
    platforms::{adopted, get_all_platforms, PLATFORMS},
};
use crate::gateway::{
    platform_env::{env_home_channel, EnvCred, PublicEnv},
    platform_registry::PlatformRegistry,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn declines_reconfigure(present: &BTreeSet<String>, keys: &[&str], confirmed: bool) -> bool {
    !confirmed && keys.iter().any(|key| present.contains(*key))
}

pub fn normalize_allowlist(users: &str) -> Option<String> {
    let normalized = users.replace(' ', "");
    (!normalized.is_empty() && !normalized.chars().any(char::is_control)).then_some(normalized)
}

pub fn parse_port(raw: &str) -> Option<u16> {
    raw.trim().parse().ok().filter(|n| *n != 0)
}

pub fn is_progress(status: &str) -> bool {
    let status = status.trim().to_lowercase();
    !status.is_empty()
        && status != "not configured"
        && !status.starts_with("partially")
        && !status.starts_with("plugin disabled")
}

pub fn missing_home_channels(present: &BTreeSet<String>) -> Vec<String> {
    PLATFORMS
        .into_iter()
        .filter_map(|name| {
            let cred = EnvCred::bundled(name)?;
            let configured = cred.credentials_present(present)
                || (name == "slack" && present.contains("SLACK_BOT_TOKEN"));
            (configured && cred.home.as_ref().is_some_and(|key| !present.contains(key)))
                .then(|| name.to_owned())
        })
        .collect()
}

/// The input map is restricted to non-secret delivery settings. No token
/// values enter the generated configuration.
pub fn delivery_proposal(config: &Value, platform: &str, env: &PublicEnv) -> Option<Value> {
    if !adopted(platform) || !config.is_object() {
        return None;
    }
    let base = EnvCred::bundled(platform)?.home?;
    let chat = env.get(&base)?.trim();
    if chat.is_empty() || chat.chars().any(char::is_control) {
        return None;
    }
    let mut next = config.clone();
    if !next["platforms"].is_null() && !next["platforms"].is_object() {
        return None;
    }
    if next["platforms"][platform].is_null() {
        next["platforms"][platform] = json!({});
    }
    if !next["platforms"][platform].is_object() {
        return None;
    }
    env_home_channel(&mut next, platform, env, &base, true);
    Some(next)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub platform: String,
    pub label: String,
    pub status: String,
    pub catalog: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ServicePlan {
    None,
    CheckInstallation,
    OfferRestart,
    RequiresAdministrator,
}

pub struct SetupResult {
    pub configured: Vec<String>,
    pub missing_home_channels: Vec<String>,
    pub service: ServicePlan,
}

pub trait SetupUi {
    fn status(&self, name: &str) -> String;
    fn choose(&mut self, choices: &[Choice], defaults: &[usize]) -> Option<Vec<usize>>;
    /// Obtain local consent, edit only this platform's profile and keep secret
    /// prompts in the local store. No adapter connection or service start.
    fn configure_local(&mut self, choice: &Choice) -> Result<(), String>;
    fn reload_plugin_settings(&mut self) -> Result<Value, String>;
    fn present_names(&self) -> BTreeSet<String>;
    fn service_running(&self) -> bool;
    fn administrator_required(&self) -> bool;
}

pub fn setup_gateway(
    config: &mut Value,
    registry: &PlatformRegistry,
    scope: Option<&str>,
    catalog: &[CatalogPlatform],
    ui: &mut impl SetupUi,
) -> Result<SetupResult, String> {
    if !config.is_object() {
        return Err("Invalid gateway configuration".into());
    }
    let mut choices: Vec<_> = get_all_platforms(registry, scope)
        .into_iter()
        .map(|info| Choice {
            status: ui.status(&info.name),
            platform: info.name,
            label: info.label,
            catalog: false,
        })
        .collect();
    for row in catalog {
        if adopted(&row.name)
            && row.blocked.is_empty()
            && !choices.iter().any(|c| c.platform == row.name)
        {
            choices.push(Choice {
                status: ui.status(&row.name),
                platform: row.name.clone(),
                label: row.title.clone(),
                catalog: true,
            });
        }
    }
    let defaults: Vec<_> = choices
        .iter()
        .enumerate()
        .filter_map(|(i, c)| (c.status == "configured").then_some(i))
        .collect();
    let selected = ui.choose(&choices, &defaults).unwrap_or_default();
    if selected.iter().any(|&i| i >= choices.len()) {
        return Err("Invalid platform selection".into());
    }
    let mut visited = BTreeSet::new();
    for index in selected {
        if !visited.insert(index) {
            continue;
        }
        let choice = &choices[index];
        let result = ui.configure_local(choice);
        if choice.catalog {
            let plugins = ui.reload_plugin_settings()?;
            if !plugins.is_object() {
                return Err("Invalid plugin settings".into());
            }
            config["plugins"] = plugins;
        }
        result?;
    }
    let configured: Vec<_> = PLATFORMS
        .into_iter()
        .filter(|name| is_progress(&ui.status(name)))
        .map(str::to_owned)
        .collect();
    let service = if !ui.service_running() {
        ServicePlan::CheckInstallation
    } else if configured.is_empty() {
        ServicePlan::None
    } else if ui.administrator_required() {
        ServicePlan::RequiresAdministrator
    } else {
        ServicePlan::OfferRestart
    };
    let missing = if configured.is_empty() {
        Vec::new()
    } else {
        missing_home_channels(&ui.present_names())
    };
    Ok(SetupResult {
        configured,
        missing_home_channels: missing,
        service,
    })
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Platform {
        catalog_platform ["_catalog_platform"],
    }
}

crate::native::inputs::required! {
    Plat {
        emoji,
        label,
    }
}

crate::native::inputs::assign! {
    Config {
        set_plugins ["plugins"],
    }
}

crate::native::inputs::checks! {
    Platform {
        has_catalog_platform ["_catalog_platform"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_only_copies_public_settings() {
        let env = PublicEnv::from([
            ("SLACK_HOME_CHANNEL".into(), " c ".into()),
            ("SLACK_BOT_TOKEN".into(), "hidden".into()),
        ]);
        let next = delivery_proposal(&json!({}), "slack", &env).unwrap();
        assert_eq!(next["platforms"]["slack"]["home_channel"]["chat_id"], "c");
        assert!(!next.to_string().contains("hidden"));
        assert!(delivery_proposal(&json!({}), "api_server", &env).is_none());
    }

    #[test]
    fn partial_setup_never_counts_as_complete() {
        assert!(!is_progress("Partially configured"));
        assert!(!is_progress("Plugin disabled by user"));
        assert!(is_progress("configured"));
        assert_eq!(parse_port("65536"), None);
        assert_eq!(normalize_allowlist("A, B").as_deref(), Some("A,B"));
    }
}
