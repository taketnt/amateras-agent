//! Local metadata binding for frozen session policy. Only opaque version
//! stamps from an authorized host-side store are compared here. No credential
//! bytes, headers, bearer tokens or authentication proxies are accepted.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_policy::{decode, restore_policy, sanitized},
    session_route_identity::resolved_route,
};
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
pub const PREFIX: &str = "profile-config-v1:";
fn unavailable() -> AuthorityRefusal {
    AuthorityRefusal::new("launch_credentials_unavailable")
}
fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
pub fn policy_identity(policy: &Value) -> SessionResult<String> {
    let mut value = restore_policy(policy).map_err(|_| unavailable())?;
    let map = value.as_object_mut().ok_or_else(unavailable)?;
    map.remove("credential_ref");
    map.remove("config_secret_ref");
    for key in [
        "editor_mcp_json",
        "client_env_json",
        "client_env_rules_json",
    ] {
        if map.get(key).is_some_and(Value::is_null) {
            map.remove(key);
        }
    }
    for key in ["coding_posture", "client_env_remote"] {
        if map.get(key).is_some_and(|v| v == false) {
            map.remove(key);
        }
    }
    if map.get("edit_approval_policy").is_some_and(|v| v == "ask") {
        map.remove("edit_approval_policy");
    }
    Ok(digest(&value))
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Route {
    Main,
    Provider(String),
    CustomProvider(String),
    Auxiliary(String),
    Fallback { section: String, index: usize },
}
fn slug(s: &str) -> String {
    s.trim().to_lowercase().replace(' ', "-")
}
fn custom_name(row: &Value) -> String {
    slug(
        row["provider_key"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| row["name"].as_str())
            .unwrap_or(""),
    )
}
impl Route {
    fn owner<'a>(&self, cfg: &'a Value) -> Option<&'a Value> {
        let row = match self {
            Self::Main => &cfg["model"],
            Self::Provider(name) => &cfg["providers"][name.as_str()],
            Self::Auxiliary(task) => &cfg["auxiliary"][task.as_str()],
            Self::CustomProvider(name) => {
                let name = slug(name);
                if name.is_empty() {
                    return None;
                }
                let mut rows = cfg["custom_providers"]
                    .as_array()?
                    .iter()
                    .filter(|v| custom_name(v) == name);
                let row = rows.next()?;
                if rows.next().is_some() {
                    return None;
                }
                row
            }
            Self::Fallback { section, index } => {
                if !matches!(section.as_str(), "fallback_model" | "fallback_providers") {
                    return None;
                }
                let entry = &cfg[section.as_str()];
                if entry.is_array() {
                    entry.get(*index)?
                } else if *index == 0 {
                    entry
                } else {
                    return None;
                }
            }
        };
        (row.is_object() && row["enabled"] != false).then_some(row)
    }
    fn binding(&self, cfg: &Value) -> Option<String> {
        let row = self.owner(cfg)?;
        let mut route = resolved_route(row, cfg);
        match self {
            Self::Provider(name) if route.0 == "auto" => route.0 = slug(name),
            Self::CustomProvider(name) => route.0 = format!("custom:{}", slug(name)),
            Self::Auxiliary(_) if matches!(route.0.as_str(), "auto" | "main") => {
                route = resolved_route(&cfg["model"], cfg)
            }
            _ => {}
        }
        if !ADOPTED_PROVIDERS.contains(&route.0.as_str()) && !route.0.starts_with("custom:") {
            return None;
        }
        if (route.0 == "custom" || route.0.starts_with("custom:")) && route.1.is_empty() {
            return None;
        }
        if !route.1.is_empty()
            && (!(route.1.starts_with("http://") || route.1.starts_with("https://"))
                || route.1.contains(['@', '?', '#', '\\'])
                || route.1.chars().any(char::is_control))
        {
            return None;
        }
        Some(digest(&json!([
            route,
            row["provider"],
            row["base_url"],
            row["url"],
            row["api_mode"],
            row["command"],
            row["args"]
        ])))
    }
    fn primary(&self, cfg: &Value) -> bool {
        let (main, base) = resolved_route(&cfg["model"], cfg);
        match self {
            Self::Main => true,
            Self::Provider(name) | Self::CustomProvider(name) => {
                main.trim_start_matches("custom:") == slug(name)
                    || !base.is_empty()
                        && self
                            .owner(cfg)
                            .and_then(|v| v["base_url"].as_str())
                            .is_some_and(|s| s.trim_end_matches('/') == base)
            }
            _ => false,
        }
    }
}
pub struct CredentialScope<'a> {
    pub home: &'a Path,
    pub profile: &'a str,
    pub session: &'a str,
}
impl CredentialScope<'_> {
    fn identity(&self) -> SessionResult<String> {
        if !self.home.is_absolute()
            || self.home.canonicalize().ok().as_deref() != Some(self.home)
            || self.profile.trim().is_empty()
            || self.session.trim().is_empty()
        {
            return Err(unavailable());
        }
        Ok(digest(&json!([
            self.home.to_str().ok_or_else(unavailable)?,
            self.profile,
            self.session
        ])))
    }
}
/// This is a trusted local sidecar. Caller-provided JSON cannot mint binding records.
pub struct ConfigReference {
    scope: String,
    policy: String,
    entries: BTreeMap<Route, (String, [u8; 32])>,
}
pub fn config_reference(
    scope: &CredentialScope<'_>,
    policy: &Value,
    versions: BTreeMap<Route, [u8; 32]>,
) -> SessionResult<ConfigReference> {
    if policy["safe_mode"] == true || policy["ignore_user_config"] == true {
        return Err(unavailable());
    }
    let config = decode(policy, "config_json").map_err(|_| unavailable())?;
    let mut entries = BTreeMap::new();
    for (route, version) in versions {
        let binding = route.binding(&config).ok_or_else(unavailable)?;
        entries.insert(route, (binding, version));
    }
    Ok(ConfigReference {
        scope: scope.identity()?,
        policy: policy_identity(policy)?,
        entries,
    })
}
pub struct RecoveredSecrets {
    pub retained: BTreeSet<Route>,
    pub dropped: BTreeSet<Route>,
}
pub fn recover_config_secrets(
    reference: &ConfigReference,
    scope: &CredentialScope<'_>,
    policy: &Value,
    current: &Value,
    mut version: impl FnMut(&Route) -> Option<[u8; 32]>,
) -> SessionResult<RecoveredSecrets> {
    if scope.identity()? != reference.scope
        || policy_identity(policy)? != reference.policy
        || !current.is_object()
    {
        return Err(unavailable());
    }
    let frozen = decode(policy, "config_json").map_err(|_| unavailable())?;
    let mut result = RecoveredSecrets {
        retained: BTreeSet::new(),
        dropped: BTreeSet::new(),
    };
    for (route, (binding, stamp)) in &reference.entries {
        if route.binding(&frozen).as_ref() != Some(binding) {
            return Err(unavailable());
        }
        if route.binding(current).as_ref() == Some(binding)
            && version(route).as_ref() == Some(stamp)
        {
            result.retained.insert(route.clone());
        } else if route.primary(&frozen) {
            return Err(unavailable());
        } else {
            result.dropped.insert(route.clone());
        }
    }
    Ok(result)
}
pub fn disable_dropped_secrets(config: &Value, dropped: &BTreeSet<Route>) -> SessionResult<Value> {
    if !config.is_object() || dropped.iter().any(|r| r.primary(config)) {
        return Err(unavailable());
    }
    let mut result = sanitized(config);
    let mut disabled = BTreeSet::new();
    for route in dropped {
        match route {
            Route::Auxiliary(task) => {
                if let Some(block) = result["auxiliary"].get_mut(task.as_str()) {
                    *block = json!({"provider":"main"});
                }
            }
            Route::Provider(name) | Route::CustomProvider(name) => {
                disabled.insert(slug(name));
            }
            _ => {}
        }
    }
    for section in ["fallback_model", "fallback_providers"] {
        let retain = |i: usize, row: &Value| {
            let (provider, _) = resolved_route(row, config);
            !dropped.contains(&Route::Fallback {
                section: section.into(),
                index: i,
            }) && (disabled.is_empty()
                || provider != "auto" && !disabled.contains(provider.trim_start_matches("custom:")))
        };
        if let Some(entries) = config[section].as_array() {
            let values: Vec<_> = entries
                .iter()
                .enumerate()
                .filter(|(i, row)| retain(*i, row))
                .map(|(_, row)| sanitized(row))
                .collect();
            result[section] = Value::Array(values);
        } else if config[section].is_object() && !retain(0, &config[section]) {
            if let Some(obj) = result.as_object_mut() {
                obj.remove(section);
            }
        }
    }
    Ok(result)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        providers,
        custom_providers,
        auxiliary,
    }
    ModelCfg {
        base_url,
    }
}
