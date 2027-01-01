//! Discover an existing, verified service. Never install one or inherit a caller environment.
use super::gateway_runtime_multiplex::{implied_host_root, ProfilePolicy};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeStartError {
    pub reason: &'static str,
    pub state: &'static str,
}
fn error(reason: &'static str) -> RuntimeStartError {
    let state = match reason {
        "service_scope_conflict" => "conflict",
        "service_draining" => "draining",
        _ => "inaccessible",
    };
    RuntimeStartError { reason, state }
}
pub type ServiceResult<T> = Result<T, RuntimeStartError>;

pub fn remaining(now: f64, deadline: f64) -> ServiceResult<f64> {
    let left = deadline - now;
    if left.is_finite() && left > 0.0 {
        Ok(left)
    } else {
        Err(error("timeout"))
    }
}

pub(crate) fn valid_profile(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

pub fn service_suffix(home: &Path, default: &Path) -> ServiceResult<String> {
    if [home, default]
        .iter()
        .any(|p| !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)))
    {
        return Err(error("profile_mismatch"));
    }
    if home == default {
        return Ok(String::new());
    }
    if home.parent().is_some_and(|p| {
        p.ends_with("profiles") && (p.parent() == Some(default) || !home.starts_with(default))
    }) {
        if let Some(name) = home
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| valid_profile(s))
        {
            return Ok(name.into());
        }
    }
    let path = home.to_str().ok_or_else(|| error("profile_mismatch"))?;
    Ok(format!("{:x}", Sha256::digest(path.as_bytes()))[..8].to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceTarget {
    Systemd {
        unit: String,
        system: bool,
    },
    Launchd {
        domain: String,
        label: String,
        bootstrap: bool,
    },
    S6(String),
    Windows(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExistingService {
    target: ServiceTarget,
    home: PathBuf,
    pub running: bool,
}
impl ExistingService {
    pub fn target(&self) -> &ServiceTarget {
        &self.target
    }
    pub fn home(&self) -> &Path {
        &self.home
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Mac(u32),
    Windows,
    S6,
    Android,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Observation {
    Absent,
    UnsupportedDomain,
    ForeignRoot,
    Disabled,
    Masked,
    Draining,
    Failed,
    LogonOnly,
    Blocked,
    Ready(bool),
}

pub fn systemd_observation(
    load: &str,
    unit_state: &str,
    active: &str,
) -> ServiceResult<Observation> {
    if matches!(unit_state, "masked" | "masked-runtime") {
        return Ok(Observation::Masked);
    }
    if load == "not-found" {
        return Ok(Observation::Absent);
    }
    if load != "loaded" {
        return Err(error("service_manager_unavailable"));
    }
    Ok(match active {
        "active" | "activating" | "reloading" => Observation::Ready(true),
        "inactive" => Observation::Ready(false),
        "failed" => Observation::Failed,
        "deactivating" => Observation::Draining,
        _ => return Err(error("service_state_unknown")),
    })
}

pub trait ServiceHost: ProfilePolicy {
    fn now(&self) -> f64;
    fn platform(&self) -> Platform;
    fn s6_root(&self) -> Option<PathBuf> {
        None
    }
    /// Return verified state only. For bootstrap, inspect the installed plist.
    fn inspect(
        &self,
        home: &Path,
        target: &ServiceTarget,
        budget: f64,
    ) -> ServiceResult<Observation>;
    fn verify_binding(&self, home: &Path, target: &ServiceTarget, budget: f64)
        -> ServiceResult<()>;
    fn approve_start(&self, service: &ExistingService) -> bool;
    /// Recheck the definition and account immediately before acting.
    fn start_verified(&self, service: &ExistingService, budget: f64) -> bool;
}

fn check(
    host: &impl ServiceHost,
    home: &Path,
    target: ServiceTarget,
    deadline: f64,
) -> ServiceResult<Option<ExistingService>> {
    let running = match host.inspect(home, &target, remaining(host.now(), deadline)?)? {
        Observation::Absent | Observation::UnsupportedDomain => return Ok(None),
        Observation::ForeignRoot if matches!(&target, ServiceTarget::Systemd { .. }) => {
            return Ok(None)
        }
        Observation::LogonOnly | Observation::Blocked
            if matches!(&target, ServiceTarget::Windows(_)) =>
        {
            return Ok(None)
        }
        Observation::Disabled => return Err(error("service_disabled")),
        Observation::Masked => return Err(error("service_masked")),
        Observation::Failed => return Err(error("service_failed")),
        Observation::Draining => return Err(error("service_draining")),
        Observation::Ready(running) => running,
        _ => return Err(error("service_identity_unverified")),
    };
    host.verify_binding(home, &target, remaining(host.now(), deadline)?)?;
    Ok(Some(ExistingService {
        target,
        home: home.to_owned(),
        running,
    }))
}

pub fn discover_existing_gateway_service(
    host: &impl ServiceHost,
    home: &Path,
    deadline: f64,
) -> ServiceResult<Option<ExistingService>> {
    remaining(host.now(), deadline)?;
    let suffix = service_suffix(home, host.default_root())?;
    let mut found = Vec::new();
    match host.platform() {
        Platform::Android => return Ok(None),
        Platform::Linux => {
            let unit = if suffix.is_empty() {
                "amateras-gateway.service".into()
            } else {
                format!("amateras-gateway-{suffix}.service")
            };
            for system in [false, true] {
                let target = ServiceTarget::Systemd {
                    unit: unit.clone(),
                    system,
                };
                found.extend(check(host, home, target, deadline)?);
            }
        }
        Platform::Mac(uid) => {
            let label = super::gateway_launchd::get_launchd_label(&suffix)
                .ok_or_else(|| error("profile_mismatch"))?;
            let mut available = Vec::new();
            for domain in [format!("gui/{uid}"), format!("user/{uid}")] {
                let target = ServiceTarget::Launchd {
                    domain: domain.clone(),
                    label: label.clone(),
                    bootstrap: false,
                };
                match host.inspect(home, &target, remaining(host.now(), deadline)?)? {
                    Observation::UnsupportedDomain => continue,
                    Observation::Absent => available.push(domain),
                    Observation::Ready(running) => {
                        host.verify_binding(home, &target, remaining(host.now(), deadline)?)?;
                        found.push(ExistingService {
                            home: home.to_owned(),
                            target,
                            running,
                        });
                    }
                    _ => return Err(error("service_manager_unavailable")),
                }
            }
            if found.is_empty() {
                let domain = available
                    .into_iter()
                    .next()
                    .ok_or_else(|| error("service_manager_unavailable"))?;
                return check(
                    host,
                    home,
                    ServiceTarget::Launchd {
                        domain,
                        label,
                        bootstrap: true,
                    },
                    deadline,
                );
            }
        }
        Platform::Windows => {
            let name = if suffix.is_empty() {
                "Amateras_Gateway".into()
            } else {
                format!("Amateras_Gateway_{suffix}")
            };
            return check(host, home, ServiceTarget::Windows(name), deadline);
        }
        Platform::S6 => {
            let root = host
                .s6_root()
                .filter(|p| p.is_absolute())
                .ok_or_else(|| error("service_identity_unverified"))?;
            let profile = if home == root.as_path() {
                "default"
            } else {
                if home.parent() != Some(root.join("profiles").as_path()) {
                    return Err(error("profile_mismatch"));
                }
                if implied_host_root(home, host).as_ref() == Some(&root) {
                    return Ok(None);
                }
                home.file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| valid_profile(s))
                    .ok_or_else(|| error("profile_mismatch"))?
            };
            let target = ServiceTarget::S6(format!("gateway-{profile}"));
            return check(host, home, target, deadline)?
                .map(Some)
                .ok_or_else(|| error("service_manager_unavailable"));
        }
    }
    if found.len() > 1 {
        return Err(error("service_scope_conflict"));
    }
    Ok(found.pop())
}

pub fn start_existing_gateway_service(
    host: &impl ServiceHost,
    service: &ExistingService,
    deadline: f64,
) -> ServiceResult<()> {
    if service.running {
        return Ok(());
    }
    if !host.approve_start(service) {
        return Err(error("start_not_authorized"));
    }
    let current = discover_existing_gateway_service(host, service.home(), deadline)?
        .ok_or_else(|| error("service_identity_unverified"))?;
    if current.target != service.target {
        return Err(error("service_identity_unverified"));
    }
    if current.running || host.start_verified(&current, remaining(host.now(), deadline)?) {
        Ok(())
    } else {
        Err(error("service_start_failed"))
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Props {
        active_state ["ActiveState"],
        load_state ["LoadState"],
        unit_file_state ["UnitFileState"],
    }
}

crate::native::inputs::checks! {
    Props {
        load_state_is_not_found ["LoadState"] eq => "not-found",
        load_state_is_not_loaded ["LoadState"] ne => "loaded",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_and_deadline() {
        let base = Path::new("/srv/.amateras");
        assert_eq!(service_suffix(base, base).unwrap(), "");
        assert_eq!(
            service_suffix(&base.join("profiles/work"), base).unwrap(),
            "work"
        );
        assert_eq!(service_suffix(Path::new("/other"), base).unwrap().len(), 8);
        assert!(remaining(1.0, 1.0).is_err());
        assert!(remaining(f64::NAN, 3.0).is_err());
    }

    #[test]
    fn never_start_failed_or_draining_units() {
        assert_eq!(
            systemd_observation("loaded", "enabled", "failed"),
            Ok(Observation::Failed)
        );
        assert_eq!(
            systemd_observation("loaded", "enabled", "deactivating"),
            Ok(Observation::Draining)
        );
        assert!(systemd_observation("loaded", "enabled", "unknown").is_err());
    }
}
