//! Service setup operates on host-supplied observations and explicitly authorized actions.
use super::{gateway_service_owner::ServiceOperation, gateway_service_writes::settings_read_only};
use serde_json::{json, Value};
use std::path::Path;

pub const SERVICE_INSTALL_QUESTION: &str = "Run Amateras in the background at login?";
pub const SERVICE_LABEL: &str = "Run Amateras in the background at login";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Systemd,
    Launchd,
    Windows,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Self::Systemd => "systemd",
            Self::Launchd => "launchd",
            Self::Windows => "windows",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Status {
    pub backend: Option<Backend>,
    pub installed: bool,
    pub running: bool,
    pub enabled: Option<bool>,
    pub container: bool,
    pub managed: bool,
    pub blocked: bool,
    pub alias_unavailable: bool,
    pub served: bool,
    pub scope_conflict: bool,
    pub inside_gateway: bool,
}

pub fn service_unavailable_reason(s: &Status) -> Option<&'static str> {
    if s.container {
        Some("container")
    } else if s.managed {
        Some("managed")
    } else if s.blocked {
        Some("termux")
    } else if s.backend.is_none() {
        Some("unsupported")
    } else if s.backend == Some(Backend::Windows) && s.alias_unavailable {
        Some("alias_unavailable")
    } else {
        None
    }
}

pub fn systemd_unit_enabled(exists: bool, owned: bool, code: i32, stdout: &str) -> Option<bool> {
    if !exists || !owned {
        return Some(false);
    }
    if code == 0 {
        return Some(true);
    }
    let word = stdout
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())?
        .to_ascii_lowercase();
    matches!(
        word.as_str(),
        "disabled" | "masked" | "masked-runtime" | "static" | "indirect" | "not-found"
    )
    .then_some(false)
}

pub fn launchd_login_enabled(exists: bool, code: i32, stdout: &str, label: &str) -> Option<bool> {
    if !exists {
        return Some(false);
    }
    if code != 0 || label.is_empty() {
        return None;
    }
    let name = format!("\"{label}\"");
    let line = stdout
        .lines()
        .find(|l| l.contains(&name))
        .unwrap_or_default();
    Some(!(line.contains("=> disabled") || line.contains("=> true")))
}

pub fn recorded_choice(config: &Value) -> Option<&str> {
    config["gateway"]["service_install_choice"]
        .as_str()
        .filter(|s| matches!(*s, "install" | "decline"))
}

pub fn service_status(status: &Status, config: &Value) -> Value {
    let reason = service_unavailable_reason(status);
    json!({"available":reason.is_none(), "backend":status.backend.map(Backend::name),
        "installed":status.installed,"enabled":if status.installed { status.enabled } else { Some(false) },
        "choice":recorded_choice(config),"managed":status.managed,"reason":reason})
}

pub fn record_service_choice(
    operation: &ServiceOperation,
    home: &Path,
    config: &mut Value,
    choice: &str,
    save: impl FnOnce(&Value) -> Result<(), String>,
) -> Result<(), String> {
    if !matches!(choice, "install" | "decline") || settings_read_only(operation, home) {
        return Err("invalid or unauthorized service choice".into());
    }
    if !config.is_object() || !(config["gateway"].is_null() || config["gateway"].is_object()) {
        return Err("invalid gateway config".into());
    }
    let mut updated = config.clone();
    updated["gateway"]["service_install_choice"] = json!(choice);
    save(&updated)?;
    *config = updated;
    Ok(())
}

pub fn wants_service_install(
    config: &Value,
    interactive: bool,
    tty: bool,
    explicit: bool,
    ask: impl FnOnce(&str) -> bool,
) -> bool {
    if explicit {
        return true;
    }
    if !(interactive && tty) {
        return false;
    }
    match recorded_choice(config) {
        Some(choice) => choice == "install",
        None if config["gateway"]["service_install_choice"].is_null() => {
            ask(SERVICE_INSTALL_QUESTION)
        }
        _ => false,
    }
}

pub fn install_after_setup(status: &Status, config: &Value, requested: bool, login: bool) -> bool {
    requested
        && service_unavailable_reason(status).is_none()
        && !status.scope_conflict
        && !status.served
        && !status.inside_gateway
        && recorded_choice(config) != Some("decline")
        && (!status.installed || login && status.enabled == Some(false))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Start,
    Restart,
    DisableLogin,
    Uninstall,
}

pub trait Host {
    /// Verify the current definition, scope, account, and explicit approval for this exact action.
    fn authorize(&self, home: &Path, backend: Backend, action: Action) -> bool;
    /// Refuse disruption of active sessions unless the caller explicitly approved it.
    fn safe_to_interrupt(&self, home: &Path) -> bool;
    /// Execute only this action and return freshly observed state. Installation must not start a process.
    fn perform(&mut self, home: &Path, backend: Backend, action: Action) -> Result<Status, String>;
}

pub fn service_action(
    host: &mut impl Host,
    operation: &ServiceOperation,
    home: &Path,
    before: &Status,
    action: Action,
) -> Result<Status, String> {
    if service_unavailable_reason(before).is_some()
        || before.scope_conflict
        || before.served
        || before.inside_gateway
        || settings_read_only(operation, home)
    {
        return Err("service changes not available for this profile".into());
    }
    let backend = before.backend.ok_or("missing service backend")?;
    if !host.authorize(home, backend, action) {
        return Err("service action not authorized".into());
    }
    if matches!(action, Action::Restart | Action::Uninstall) && !host.safe_to_interrupt(home) {
        return Err("active sessions prevent service change".into());
    }
    if action != Action::Install && !before.installed {
        return Err("service not installed".into());
    }
    let after = host.perform(home, backend, action)?;
    let confirmed = match action {
        Action::Install => after.installed,
        Action::Start | Action::Restart => after.running,
        Action::DisableLogin => after.enabled == Some(false) && (!before.running || after.running),
        Action::Uninstall => !after.installed && !after.running && after.enabled != Some(true),
    };
    if !confirmed || after.backend != Some(backend) {
        return Err("service change not confirmed".into());
    }
    Ok(after)
}

/// Return the next proposed action. Installation and startup are separate approvals.
pub fn ensure_gateway_service(status: &Status, importing: bool, install: bool) -> Option<Action> {
    if status.running
        || status.served
        || status.scope_conflict
        || status.inside_gateway
        || service_unavailable_reason(status).is_some()
    {
        return None;
    }
    if status.installed {
        Some(Action::Start)
    } else if !importing && install {
        Some(Action::Install)
    } else {
        None
    }
}

crate::hermes_cli::config::readers! {
    GwCfg {
        service_install_choice,
    }
    GatewayCfg {
        service_install_choice,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        gateway,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        gateway,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    GatewayCfg {
        service_install_choice,
    }
    GwCfg {
        service_install_choice,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_gateway insert ["gateway"] => {},
    }
    Current {
        setdefault_gateway insert ["gateway"] => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_probes_are_unknown() {
        assert_eq!(systemd_unit_enabled(true, true, 1, "unreachable"), None);
        assert_eq!(
            systemd_unit_enabled(true, true, 1, "masked-runtime"),
            Some(false)
        );
        assert_eq!(
            launchd_login_enabled(true, 0, "\"app\" => true", "app"),
            Some(false)
        );
        let s = Status {
            backend: Some(Backend::Systemd),
            installed: true,
            ..Default::default()
        };
        assert!(!install_after_setup(&s, &json!({}), true, true));
    }

    #[test]
    fn never_prompt_or_install_during_unattended_import() {
        let s = Status {
            backend: Some(Backend::Launchd),
            ..Default::default()
        };
        assert!(!wants_service_install(
            &json!({}),
            true,
            false,
            false,
            |_| panic!("non-tty")
        ));
        assert_eq!(ensure_gateway_service(&s, true, true), None);
    }

    #[test]
    fn failed_save_preserves_memory() {
        let dir = std::env::temp_dir();
        let op = ServiceOperation::new(&dir, 100).unwrap();
        let mut config = json!({});
        assert!(
            record_service_choice(&op, &dir, &mut config, "install", |_| Err("failed".into()))
                .is_err()
        );
        assert_eq!(config, json!({}));
    }
}
