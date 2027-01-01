//! Resolve the task's effective primary model without probing providers or credentials.
use super::kanban_worker_log::open_task_worker_log;
use crate::{
    gateway::session_route_identity::profile_route_identity, providers::Registry,
    utils::urls::base_url_hostname,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
};

/// Metadata belongs to the assignee's profile. Values here are non-secret configuration only.
#[derive(Default)]
pub struct Routes {
    pub defaults: BTreeMap<String, String>,
    pub turn_providers: BTreeMap<String, String>,
    pub url_settings: BTreeMap<String, String>,
    pub url_keys: BTreeMap<String, String>,
    pub fallback_available: bool,
}
fn text<'a>(row: &'a Value, k: &str) -> &'a str {
    row[k].as_str().unwrap_or("").trim()
}
fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..=127).contains(&b))
                || (a == 198 && matches!(b, 18 | 19))
                || (a == 192 && b == 0 && c == 0 && !matches!(v.octets()[3], 9 | 10))
        }
        IpAddr::V6(v) => {
            if let Some(mapped) = v.to_ipv4_mapped() {
                return local_ip(IpAddr::V4(mapped));
            }
            let first = v.segments()[0];
            v.is_loopback()
                || v.is_unspecified()
                || first & 0xfe00 == 0xfc00
                || first & 0xffc0 == 0xfe80
                || (first == 0x2001 && v.segments()[1] == 0xdb8)
        }
    }
}
pub fn self_hosted(url: &str) -> bool {
    let host = base_url_hostname(url);
    if host.is_empty() {
        return false;
    }
    if let Ok(addr) = host.parse::<IpAddr>() {
        return local_ip(addr);
    }
    !host.contains('.')
        || [
            ".localhost",
            ".local",
            ".lan",
            ".internal",
            ".home",
            ".localdomain",
            ".ts.net",
            ".home.arpa",
        ]
        .iter()
        .any(|suffix| host.ends_with(*suffix))
}
fn named<'a>(identity: &str, cfg: &'a Value) -> Option<&'a Value> {
    let key = identity.strip_prefix("custom:")?;
    let matches = |name: &str, v: &Value| {
        v["enabled"] != false
            && !text(v, "base_url").is_empty()
            && name.trim().to_lowercase().replace(' ', "-") == key
    };
    if let Some(rows) = cfg["providers"].as_object() {
        if let Some((_, entry)) = rows.iter().find(|(k, v)| matches(k, v)) {
            return Some(entry);
        }
    }
    cfg["custom_providers"]
        .as_array()?
        .iter()
        .find(|v| matches(text(v, "name"), v))
}
fn configured<'a>(routes: &'a Routes, key: &str) -> &'a str {
    if !key.ends_with("_BASE_URL") {
        return "";
    }
    routes
        .url_settings
        .get(key)
        .map(|s| s.trim())
        .unwrap_or_default()
}
fn route_base_url(
    identity: &str,
    held: &Value,
    entry: Option<&Value>,
    routes: &Routes,
    registry: Option<&Registry>,
) -> String {
    let base = text(held, "base_url");
    if let Some(v) = entry {
        return text(v, "base_url").into();
    }
    if matches!(identity, "custom" | "openrouter") {
        if matches!(
            text(held, "provider").to_ascii_lowercase().as_str(),
            "llamacpp" | "llama-cpp" | "llama.cpp"
        ) {
            return "http://127.0.0.1".into();
        }
        return [
            configured(routes, "CUSTOM_BASE_URL"),
            base,
            configured(routes, "OPENROUTER_BASE_URL"),
        ]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .into();
    }
    let profile = registry
        .and_then(|r| r.get_provider_profile(identity))
        .map(|p| p.as_mapping());
    let key = routes
        .url_keys
        .get(identity)
        .map(String::as_str)
        .or_else(|| {
            profile
                .map(|v| text(v, "base_url_env_var"))
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(match identity {
            "anthropic" => "ANTHROPIC_BASE_URL",
            "azure-foundry" => "AZURE_FOUNDRY_BASE_URL",
            _ => "",
        });
    let urls = [
        configured(routes, key),
        base,
        profile.map_or("", |p| text(p, "base_url")),
    ];
    urls.iter()
        .copied()
        .find(|u| self_hosted(u))
        .or_else(|| urls.iter().copied().find(|s| !s.is_empty()))
        .unwrap_or("")
        .into()
}
pub fn task_model(
    task: &Value,
    config: &Value,
    routes: &Routes,
    registry: Option<&Registry>,
) -> (String, bool) {
    if let Some(model) = task["model_override"].as_str().filter(|s| !s.is_empty()) {
        return (model.into(), false);
    }
    let held = &config["model"];
    if let Some(model) = held.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return (model.into(), false);
    }
    let model = if held["default"].as_str().is_some_and(|s| !s.is_empty()) {
        text(held, "default")
    } else {
        text(held, "model")
    };
    if !model.is_empty() {
        return (model.into(), false);
    }
    let id = profile_route_identity(config);
    let entry = named(&id, config);
    if let Some(model) = entry.map(|v| text(v, "model")).filter(|m| !m.is_empty()) {
        return (model.into(), false);
    }
    let provider = text(held, "provider").to_lowercase();
    let identity = if entry.is_none() && !matches!(id.as_str(), "auto" | "custom" | "openrouter") {
        if matches!(provider.as_str(), "llamacpp" | "llama-cpp" | "llama.cpp") {
            "custom"
        } else {
            routes
                .turn_providers
                .get(&provider)
                .map_or(id.as_str(), String::as_str)
        }
    } else {
        id.as_str()
    };
    if identity == "auto" || self_hosted(&route_base_url(identity, held, entry, routes, registry)) {
        return (String::new(), false);
    }
    let model = if entry.is_some() {
        String::new()
    } else {
        routes.defaults.get(identity).cloned().unwrap_or_default()
    };
    let unresolved = model.is_empty() && !routes.fallback_available;
    (model, unresolved)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreflightError {
    ProfileConfigUnavailable(String),
    MissingModel(String),
    InvalidProfile,
    LogUnavailable,
}
pub struct ProfileConfig {
    pub config: Value,
    pub routes: Routes,
}
pub trait ProfileHost {
    fn resolve_home(&self, profile: &str) -> Option<PathBuf>;
    /// Verify the assigned scope even for a pinned task. Do not load the configuration for pinned tasks.
    fn enter_scope(&self, profile: &str, home: &Path) -> Result<(), PreflightError>;
    /// Return None for unreadable files to defer to the authoritative owner. Backend outages are errors.
    fn effective_config(&self, home: &Path) -> Result<Option<ProfileConfig>, PreflightError>;
    fn registry(&self, home: &Path) -> Option<&Registry>;
}
pub fn missing_model_detail(profile: &str, home: &Path) -> String {
    let root = home
        .parent()
        .filter(|p| p.ends_with("profiles"))
        .and_then(Path::parent)
        .unwrap_or(home);
    format!("No model configured for profile {profile}. Pin one on this card with `amateras kanban set-model`, or run `amateras -p {profile} model` with AMATERAS_HOME={}",root.display())
}
pub fn refuse_unresolved_model(
    host: &impl ProfileHost,
    task: &Value,
    kanban_home: &Path,
    board: Option<&str>,
    log_cfg: &Value,
) -> Result<(), PreflightError> {
    let profile = text(task, "assignee").to_lowercase();
    if profile.is_empty()
        || profile.contains(['/', '\\'])
        || profile.chars().any(char::is_control)
        || matches!(profile.as_str(), "." | "..")
    {
        return Err(PreflightError::InvalidProfile);
    }
    let Some(home) = host.resolve_home(&profile) else {
        return Ok(());
    };
    host.enter_scope(&profile, &home)?;
    if task["model_override"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        return Ok(());
    }
    let Some(cfg) = host.effective_config(&home)? else {
        return Ok(());
    };
    if !task_model(task, &cfg.config, &cfg.routes, host.registry(&home)).1 {
        return Ok(());
    }
    let id = text(task, "id");
    let arg = board
        .filter(|s| !s.is_empty())
        .map(|s| format!(" --board {s}"))
        .unwrap_or_default();
    let message = format!(
        "{}. Then run `amateras kanban{arg} unblock {id}` if it was blocked.",
        missing_model_detail(&profile, &home)
    );
    let mut log = open_task_worker_log(kanban_home, id, board, log_cfg)
        .map_err(|_| PreflightError::LogUnavailable)?;
    writeln!(log, "Kanban worker refused: {message}")
        .map_err(|_| PreflightError::LogUnavailable)?;
    Err(PreflightError::MissingModel(message))
}
crate::hermes_cli::config::readers! {
    Config {
        model,
    }
}

crate::native::failure::named! {
    ProfileConfigUnavailable: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url,
        model || "",
    }
}

crate::native::inputs::required! {
    Entry {
        model,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Held {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model,
    }
    Held {
        base_url || "",
        default_field ["default"],
        model,
        provider || "",
    }
}

crate::native::inputs::normalized! {
    Entry {
        model_strip ["model"] trim true true => "",
    }
    Held {
        base_url_strip ["base_url"] trim false true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn named_and_private_endpoints_before_defaults() {
        let mut routes = Routes::default();
        assert!(self_hosted("http://[::1]:9090/v1"));
        assert!(!self_hosted("http://[2606:4700:4700::1111]/v1"));
        assert!(self_hosted("https://node.home.arpa"));
        assert!(self_hosted("http://100.100.1.2"));
        let c = json!({"model":{"provider":"demo"},"providers":{"demo":{"base_url":"https://example.org/v1","model":"named"}}});
        assert_eq!(
            task_model(&json!({}), &c, &routes, None),
            ("named".into(), false)
        );
        let c = json!({"model":{"provider":"anthropic"}});
        assert!(task_model(&json!({}), &c, &routes, None).1);
        routes.defaults.insert("anthropic".into(), "default".into());
        routes
            .url_settings
            .insert("ANTHROPIC_BASE_URL".into(), "http://server.lan".into());
        assert_eq!(
            task_model(&json!({}), &c, &routes, None),
            (String::new(), false)
        );
        assert_eq!(
            task_model(&json!({"model_override":"fixed"}), &c, &routes, None),
            ("fixed".into(), false)
        );
    }
}
