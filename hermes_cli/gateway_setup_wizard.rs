//! Offline gateway setup. The host collects sensitive inputs locally, never through this API.
use super::{
    gateway_service_owner::ServiceOperation,
    gateway_service_writes::settings_read_only,
    gateway_setup_service::{ensure_gateway_service, service_unavailable_reason, Action, Status},
};
use crate::gateway::platform_registry::{PlatformRegistry, SUPPORTED};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformStatus {
    Missing,
    Partial,
    Configured,
    Disabled,
    CannotInstall,
}

impl PlatformStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => "not configured",
            Self::Partial => "partially configured",
            Self::Configured => "configured",
            Self::Disabled => "plugin disabled",
            Self::CannotInstall => "not installed · cannot install here",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub key: &'static str,
    pub label: String,
    pub status: PlatformStatus,
}

pub fn all_platforms(
    registry: &PlatformRegistry,
    profile: Option<&str>,
    mut inspect: impl FnMut(&str) -> PlatformStatus,
) -> Vec<Row> {
    SUPPORTED
        .into_iter()
        .filter(|name| matches!(*name, "slack" | "a2a" | "teams" | "google_chat" | "line"))
        .map(|key| {
            let entry = registry.get(profile, key);
            Row {
                key,
                label: entry
                    .map(|e| e.label.clone())
                    .unwrap_or_else(|| key.to_owned()),
                status: if entry.is_some() {
                    inspect(key)
                } else {
                    PlatformStatus::CannotInstall
                },
            }
        })
        .collect()
}

pub fn prompt_csv(input: &str) -> String {
    input.replace(' ', "")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Pair,
    Decline,
    Deny,
    Open,
    Allowlist,
}

impl Access {
    pub fn unauthorized_dm_behavior(self) -> Option<&'static str> {
        match self {
            Self::Pair => Some("pair"),
            Self::Decline => Some("decline"),
            Self::Deny => Some("ignore"),
            Self::Open | Self::Allowlist => None,
        }
    }
}

pub fn wizard_post_setup(rows: &[Row], service: &Status) -> Option<Action> {
    if !rows.iter().any(|r| r.status == PlatformStatus::Configured)
        || service.served
        || service.inside_gateway
        || service.scope_conflict
        || service_unavailable_reason(service).is_some()
    {
        return None;
    }
    if service.running {
        Some(Action::Restart)
    } else {
        ensure_gateway_service(service, false, true)
    }
}

pub trait WizardHost {
    /// Local configuration snapshot only.
    fn status(&self, key: &str) -> PlatformStatus;
    fn select(&mut self, rows: &[Row]) -> Option<usize>;
    fn confirm_reconfigure(&mut self, key: &str) -> bool;
    fn access(&mut self, key: &str) -> Option<Access>;
    fn confirm_open_access(&mut self, key: &str) -> bool;
    fn authorize(&self, home: &Path, key: &str, access: Access) -> bool;
    /// Persist settings locally without activating transports. Collect any
    /// credentials or allowlist directly in the host. Deny by default.
    fn configure(&mut self, home: &Path, key: &str, access: Access) -> Result<(), String>;
}

/// Returns a proposal only. The caller must separately confirm and authorize
/// the action through gateway_setup_service::service_action.
pub fn gateway_setup(
    host: &mut impl WizardHost,
    registry: &PlatformRegistry,
    profile: Option<&str>,
    operation: &ServiceOperation,
    home: &Path,
    service: &Status,
) -> Result<Option<Action>, String> {
    if service.managed || settings_read_only(operation, home) {
        return Err("gateway setup unavailable for this profile".into());
    }
    loop {
        let rows = all_platforms(registry, profile, |name| host.status(name));
        let Some(index) = host.select(&rows) else {
            return Ok(wizard_post_setup(&rows, service));
        };
        let row = rows.get(index).ok_or("invalid platform choice")?;
        let key = row.key;
        match row.status {
            PlatformStatus::CannotInstall | PlatformStatus::Disabled => {
                return Err("platform is unavailable".into());
            }
            PlatformStatus::Configured if !host.confirm_reconfigure(key) => continue,
            _ => (),
        }
        let Some(access) = host.access(key) else {
            continue;
        };
        if access == Access::Open && !host.confirm_open_access(key) {
            continue;
        }
        if settings_read_only(operation, home) || !host.authorize(home, key, access) {
            return Err("platform configuration not authorized".into());
        }
        host.configure(home, key, access)?;
    }
}

pub fn lookup_wizard_backend_labels(key: &str) -> Option<&'static str> {
    match key {
        "systemd" => Some("systemd"),
        "launchd" => Some("launchd"),
        "windows" => Some("Scheduled Task"),
        _ => None,
    }
}

pub const ORDERED_WIZARD_BANNER: &[&str] = &[
    "┌─────────────────────────────────────────────────────────┐",
    "│             ☤ Gateway Setup                            │",
    "├─────────────────────────────────────────────────────────┤",
    "│  Configure messaging platforms and the gateway service. │",
    "│  Press Ctrl+C at any time to exit.                     │",
    "└─────────────────────────────────────────────────────────┘",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        already_installed,
        warnings,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Platform {
        catalog_platform ["_catalog_platform"],
        install_hint,
        registry_entry ["_registry_entry"],
        setup_instructions,
        vars,
    }
}

crate::native::inputs::required! {
    Platform {
        emoji,
        install_hint,
        key,
        label,
        vars,
    }
    Result {
        error,
        install_command,
        ok,
        platforms,
        plugin_name,
    }
    Var {
        help,
        name,
        prompt,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Platform {
        key,
    }
    Var {
        is_allowlist,
    }
}

crate::native::inputs::checks! {
    Platform {
        has_install_hint ["install_hint"] truthy,
        has_vars ["vars"] truthy,
        key_is_telegram ["key"] eq => "telegram",
    }
    Var {
        has_is_allowlist ["is_allowlist"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::super::gateway_setup_service::Backend;
    use super::*;

    #[test]
    fn only_adopted_platforms_and_no_implicit_post_setup() {
        let rows = all_platforms(&PlatformRegistry::bundled(), None, |_| {
            PlatformStatus::Missing
        });
        assert_eq!(rows.len(), 5);
        assert!(!rows.iter().any(|r| r.key == "api_server"));
        let status = Status {
            backend: Some(Backend::Systemd),
            ..Default::default()
        };
        assert_eq!(wizard_post_setup(&rows, &status), None);
    }

    #[test]
    fn never_restart_shared_service() {
        let rows = [Row {
            key: "line",
            label: "LINE".into(),
            status: PlatformStatus::Configured,
        }];
        let mut status = Status {
            backend: Some(Backend::Systemd),
            installed: true,
            running: true,
            ..Default::default()
        };
        assert_eq!(wizard_post_setup(&rows, &status), Some(Action::Restart));
        status.served = true;
        assert_eq!(wizard_post_setup(&rows, &status), None);
    }
}
