//! Respect supervisor ownership and verify a fresh process before reporting success.
use super::gateway_runtime_replace::Owner;
use crate::gateway::control_socket::launch_supervisor;
use serde_json::Value;
use std::path::Path;

pub const SUPERVISED_REPLACEMENT_VERIFY_TIMEOUT: f64 = 15.0;

pub fn gateway_declares_external_supervisor(
    pid: u32,
    identity: &Value,
    argv: Option<&[String]>,
    status: &Value,
) -> bool {
    if pid <= 1 {
        return false;
    }
    if identity["pid"].as_u64() == Some(pid.into())
        && launch_supervisor(identity).is_some_and(|name| name != "manual")
    {
        return true;
    }
    if let Some(args) = argv {
        return args.iter().any(|s| s == "--external-supervisor");
    }
    status["pid"].as_u64() == Some(pid.into())
        && status["argv"].as_array().is_some_and(|args| {
            args.iter()
                .any(|s| s.as_str() == Some("--external-supervisor"))
        })
}

pub fn waits_until_idle(identity: &Value) -> bool {
    let Some(version) = identity["code_version"].as_str() else {
        return false;
    };
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts = core.split('.');
    let mut triple = [0u64; 3];
    for v in &mut triple {
        let Some(s) = parts.next() else { return false };
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Ok(n) = s.parse() else { return false };
        *v = n;
    }
    parts.next().is_none() && triple >= [0, 23, 2]
}

pub struct Snapshot {
    pub owner: Owner,
    pub identity: Value,
    pub argv: Option<Vec<String>>,
    pub status: Value,
}

impl Snapshot {
    fn supervised(&self) -> bool {
        gateway_declares_external_supervisor(
            self.owner.pid,
            &self.identity,
            self.argv.as_deref(),
            &self.status,
        )
    }
    fn matches(&self, home: &Path) -> bool {
        self.owner.control == home
            && self.owner.pid > 1
            && self.owner.start_time > 0
            && self.identity["pid"].as_u64() == Some(self.owner.pid.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Graceful,
    OnceIdle,
    Foreground,
    Detached,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    Pending,
    Replaced(u32),
}

pub trait RestartHost {
    fn now(&self) -> f64;
    fn wait(&self, seconds: f64) -> bool;
    /// Return only local, authenticated snapshots with a live start-time fingerprint.
    fn current(&self, home: &Path) -> Result<Option<Snapshot>, &'static str>;
    fn approve(&self, home: &Path, action: Action, owner: Option<&Owner>, force: bool) -> bool;
    fn systemd_owner(&self, owner: &Owner) -> Result<bool, &'static str>;
    fn supports_idle_restart(&self) -> bool;
    fn is_s6(&self) -> bool;
    fn loop_healthy(&self, owner: &Owner) -> bool;
    fn prepare_profile_relaunch(&self, owner: &Owner) -> bool;
    /// Check PID, profile and start time again before issuing the approved signal.
    fn request_verified(&self, owner: &Owner, action: Action, budget: f64) -> bool;
    fn restart_pending(&self, owner: &Owner) -> bool;
    /// Acquire the profile lock only if no new owner took over.
    fn start_if_vacant(&self, home: &Path, detached: bool, force: bool) -> bool;
}

pub fn wait_for_supervised_gateway_replacement(
    host: &impl RestartHost,
    previous: &Owner,
    timeout: f64,
) -> Option<u32> {
    if !timeout.is_finite() {
        return None;
    }
    let deadline = host.now() + timeout.max(0.5);
    loop {
        if let Ok(Some(next)) = host.current(&previous.control) {
            if next.matches(&previous.control)
                && next.owner.pid != previous.pid
                && next.supervised()
            {
                return Some(next.owner.pid);
            }
        }
        let before = host.now();
        let left = deadline - before;
        if !left.is_finite() || left <= 0.0 || !host.wait(left.min(0.5)) || host.now() <= before {
            return None;
        }
    }
}

pub fn restart_externally_supervised_gateway(
    host: &impl RestartHost,
    home: &Path,
    budget: f64,
) -> Result<Restart, &'static str> {
    let snapshot = host.current(home)?.ok_or("no gateway")?;
    let owner = &snapshot.owner;
    if !snapshot.matches(home) || !snapshot.supervised() {
        return Err("unverified supervisor");
    }
    if !budget.is_finite()
        || budget < 0.0
        || !host.approve(home, Action::Graceful, Some(owner), false)
    {
        return Err("restart denied");
    }
    if !host.request_verified(owner, Action::Graceful, budget) {
        return host
            .restart_pending(owner)
            .then_some(Restart::Pending)
            .ok_or("restart not confirmed");
    }
    wait_for_supervised_gateway_replacement(host, owner, SUPERVISED_REPLACEMENT_VERIFY_TIMEOUT)
        .map(Restart::Replaced)
        .ok_or("supervisor did not restart the gateway")
}

pub fn request_restart_once_idle(host: &impl RestartHost, home: &Path) -> bool {
    let Ok(Some(snapshot)) = host.current(home) else {
        return false;
    };
    let owner = &snapshot.owner;
    if !snapshot.matches(home)
        || !waits_until_idle(&snapshot.identity)
        || !host.supports_idle_restart()
        || host.is_s6()
        || !host.loop_healthy(owner)
        || !host.approve(home, Action::OnceIdle, Some(owner), false)
    {
        return false;
    }
    let armed = matches!(
        launch_supervisor(&snapshot.identity),
        Some("systemd" | "launchd" | "external")
    ) || snapshot
        .argv
        .as_ref()
        .is_some_and(|args| args.iter().any(|s| s == "--external-supervisor"))
        || (snapshot.status["pid"].as_u64() == Some(owner.pid.into())
            && snapshot.status["restart_requested"] == true)
        || host.prepare_profile_relaunch(owner);
    armed && host.request_verified(owner, Action::OnceIdle, 0.0)
}

pub fn refuse_restart_of_service_managed_gateway(
    host: &impl RestartHost,
    owner: &Owner,
) -> Result<(), &'static str> {
    if host.systemd_owner(owner)? {
        Err("restart through the owning systemd unit")
    } else {
        Ok(())
    }
}

pub fn start_restart_replacement(
    host: &impl RestartHost,
    home: &Path,
    detached: bool,
    force: bool,
) -> Result<(), &'static str> {
    if let Some(snapshot) = host.current(home)? {
        refuse_restart_of_service_managed_gateway(host, &snapshot.owner)?;
        return Err("gateway still owned");
    }
    let action = if detached {
        Action::Detached
    } else {
        Action::Foreground
    };
    if !home.is_absolute() || !host.approve(home, action, None, force) {
        return Err("replacement denied");
    }
    host.start_if_vacant(home, detached, force)
        .then_some(())
        .ok_or("replacement not started")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        argv,
        pid,
        restart_requested,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        code_version || "",
        pid,
    }
}

crate::native::inputs::checks! {
    Record {
        has_restart_requested ["restart_requested"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn trusted_supervisor_must_match_the_requested_pid() {
        let id = json!({"pid":42,"supervisor":"launchd"});
        assert!(gateway_declares_external_supervisor(
            42,
            &id,
            None,
            &Value::Null
        ));
        assert!(!gateway_declares_external_supervisor(
            43,
            &id,
            None,
            &Value::Null
        ));
        assert!(!gateway_declares_external_supervisor(
            1,
            &id,
            None,
            &Value::Null
        ));
    }

    #[test]
    fn old_or_unknown_versions_cannot_arm_an_idle_restart() {
        assert!(!waits_until_idle(&json!({"code_version":"0.23.1"})));
        assert!(waits_until_idle(&json!({"code_version":"v0.23.2"})));
        assert!(!waits_until_idle(&json!({})));
    }
}
