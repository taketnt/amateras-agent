//! Verified, deadline-bounded retirement of a local gateway. Process control
//! remains with the explicitly authorized host. No PID-only stop is accepted.
use super::gateway_runtime_multiplex::multiplexer_root_for;
use crate::gateway::run_sessions_only::running_gateway_is_sessions_only;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const GRACEFUL_STOP_SECONDS: f64 = 10.0;
pub const FORCED_STOP_SECONDS: f64 = 5.0;

pub fn refusal_detail(code: &str) -> Option<&'static str> {
    Some(match code {
        "owner_newer" => {
            "A newer Amateras owns this profile. Update Amateras or run amateras gateway stop."
        }
        "foreign_install" => {
            "Another installation owns this profile. Run amateras gateway stop there."
        }
        "owner_unverified" => {
            "The older gateway could not be verified. Check amateras gateway status."
        }
        "owner_did_not_exit" => "The older gateway did not exit. Check amateras gateway status.",
        "owner_unreachable" => "The older gateway was unreachable. Check amateras gateway status.",
        _ => return None,
    })
}

#[derive(Debug, PartialEq)]
pub struct Owner {
    pub control: PathBuf,
    pub pid: u32,
    pub start_time: u64,
}

pub enum Identify {
    Missing,
    Unreachable,
    Found(Value),
}

pub enum Stop {
    Sent,
    Gone,
    Refused,
}

pub trait Host {
    fn root(&self) -> &Path;
    fn now(&self) -> f64;
    fn parent_pid(&self) -> u32;
    fn identify(&self, control: &Path, timeout: f64) -> Identify;
    /// Start-time fingerprint of a verified live process, in the PID record's units.
    fn start_time(&self, pid: u32) -> Option<u64>;
    fn sessions_only(&self, home: &Path, pid: u32) -> bool {
        running_gateway_is_sessions_only(home, pid)
    }
    fn has_live_work(&self, home: &Path) -> bool;
    /// Authorize this scope and write its planned-stop marker. Recheck the exact
    /// owner, and any sessions-only idle condition, before changing state.
    fn plan_stop(&self, owner: &Owner, sessions_only: bool) -> bool;
    /// Revalidate the same process incarnation and explicit permission at signal time.
    fn stop(&self, owner: &Owner, force: bool) -> Stop;
    fn wait_gone(&self, owner: &Owner, seconds: f64) -> bool;
    fn windows(&self) -> bool {
        cfg!(windows)
    }
}

fn same(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_str()
            .zip(b.to_str())
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(y))
    } else {
        a == b
    }
}

pub fn verified_owner(
    host: &impl Host,
    control: &Path,
    payload: &Value,
) -> Result<Owner, &'static str> {
    if payload["runtime_protocol"].as_u64().is_some_and(|v| v > 1) {
        return Err("owner_newer");
    }
    let foreign = "foreign_install";
    let unverified = "owner_unverified";
    let root = host.root().canonicalize().map_err(|_| foreign)?;
    let control = control.canonicalize().map_err(|_| foreign)?;
    let claimed = Path::new(payload["amateras_home"].as_str().ok_or(foreign)?);
    if !claimed.is_absolute()
        || !same(&claimed.canonicalize().map_err(|_| foreign)?, &control)
        || !(same(&control, &root)
            || control
                .parent()
                .is_some_and(|dir| same(dir, &root.join("profiles"))))
    {
        return Err(foreign);
    }
    let pid = payload["pid"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|pid| *pid > 1 && *pid != std::process::id() && *pid != host.parent_pid())
        .ok_or(unverified)?;
    if payload["kind"] != "amateras-gateway" {
        return Err(unverified);
    }
    let recorded = payload["start_time"]
        .as_u64()
        .or_else(|| payload["start_time"].as_str()?.parse().ok())
        .filter(|n| *n > 0)
        .ok_or(unverified)?;
    let current = host.start_time(pid).filter(|n| *n > 0).ok_or(unverified)?;
    if current.abs_diff(recorded) > 200 {
        return Err(unverified);
    }
    Ok(Owner {
        control,
        pid,
        start_time: current,
    })
}

pub fn sessions_only_owner_replaceable(host: &impl Host, home: &Path, pid: u32) -> bool {
    host.sessions_only(home, pid) && !host.has_live_work(home)
}

pub fn retire_sessions_only_owner(host: &impl Host, home: &Path, pid: u32, seconds: f64) -> bool {
    if !seconds.is_finite() || seconds <= 0.0 || !sessions_only_owner_replaceable(host, home, pid) {
        return false;
    }
    retire(host, home, host.now() + seconds, Some(pid)).is_ok()
}

pub fn replace_incompatible_owner(
    host: &impl Host,
    home: &Path,
    deadline: f64,
) -> Result<(), &'static str> {
    retire(host, home, deadline, None)
}

fn retire(
    host: &impl Host,
    home: &Path,
    deadline: f64,
    expected: Option<u32>,
) -> Result<(), &'static str> {
    let unreachable = "owner_unreachable";
    let refused = "owner_did_not_exit";
    let mut found = None;
    let root = multiplexer_root_for(home, host.root());
    for control in [Some(home), root.as_deref()].into_iter().flatten() {
        let budget = deadline - host.now();
        if !budget.is_finite() || budget <= 0.0 {
            return Err(unreachable);
        }
        match host.identify(control, budget.min(2.0)) {
            Identify::Missing => continue,
            Identify::Unreachable => return Err(unreachable),
            Identify::Found(payload) => {
                found = Some(verified_owner(host, control, &payload)?);
                break;
            }
        }
    }
    let Some(owner) = found else {
        return Ok(());
    };
    if expected
        .is_some_and(|pid| pid != owner.pid || !sessions_only_owner_replaceable(host, home, pid))
        || host.start_time(owner.pid) != Some(owner.start_time)
    {
        return Err("owner_unverified");
    }
    if !host.plan_stop(&owner, expected.is_some()) {
        return Err(refused);
    }
    let grace = (deadline - host.now() - FORCED_STOP_SECONDS).clamp(1.0, GRACEFUL_STOP_SECONDS);
    let signal = |force| {
        if host.start_time(owner.pid) != Some(owner.start_time) {
            return Stop::Refused;
        }
        host.stop(&owner, force)
    };
    let gone = |seconds| host.wait_gone(&owner, seconds).then_some(()).ok_or(refused);
    if !host.windows() {
        match signal(false) {
            Stop::Gone => return Ok(()),
            Stop::Refused => return gone(0.0),
            Stop::Sent => {}
        }
    }
    if host.wait_gone(&owner, grace) {
        return Ok(());
    }
    match signal(true) {
        Stop::Gone => Ok(()),
        Stop::Refused => gone(0.0),
        Stop::Sent => gone(FORCED_STOP_SECONDS),
    }
}

crate::native::inputs::fields! {
    Payload {
        kind,
        pid,
        runtime_protocol,
        start_time,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;

    struct Fake {
        root: PathBuf,
        pid: u32,
        current: Cell<u64>,
        signals: Cell<u32>,
    }

    impl Host for Fake {
        fn root(&self) -> &Path {
            &self.root
        }
        fn now(&self) -> f64 {
            1.0
        }
        fn parent_pid(&self) -> u32 {
            2
        }
        fn identify(&self, _: &Path, _: f64) -> Identify {
            Identify::Found(json!({
                "kind":"amateras-gateway","pid":self.pid,
                "start_time":500,"amateras_home":self.root,
            }))
        }
        fn start_time(&self, _: u32) -> Option<u64> {
            Some(self.current.get())
        }
        fn has_live_work(&self, _: &Path) -> bool {
            true
        }
        fn sessions_only(&self, _: &Path, _: u32) -> bool {
            true
        }
        fn plan_stop(&self, _: &Owner, _: bool) -> bool {
            true
        }
        fn stop(&self, _: &Owner, force: bool) -> Stop {
            assert!(!force);
            self.signals.set(self.signals.get() + 1);
            self.current.set(900);
            Stop::Sent
        }
        fn wait_gone(&self, _: &Owner, _: f64) -> bool {
            false
        }
        fn windows(&self) -> bool {
            false
        }
    }

    #[test]
    fn deny_newer_or_busy_and_never_force_reused_pid() {
        let f = Fake {
            root: std::env::temp_dir().canonicalize().unwrap(),
            pid: if std::process::id() == 41 { 42 } else { 41 },
            current: Cell::new(500),
            signals: Cell::new(0),
        };
        let newer = json!({"runtime_protocol":2});
        assert_eq!(verified_owner(&f, f.root(), &newer), Err("owner_newer"));
        assert!(!retire_sessions_only_owner(&f, f.root(), f.pid, 20.0));
        assert_eq!(f.signals.get(), 0);
        assert_eq!(
            replace_incompatible_owner(&f, f.root(), 21.0),
            Err("owner_did_not_exit")
        );
        assert_eq!(f.signals.get(), 1);
        assert_eq!(
            replace_incompatible_owner(&f, f.root(), 21.0),
            Err("owner_unverified")
        );
    }
}
