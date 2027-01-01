//! Pausing package gateways with durable, attempt-scoped cancellation.
use crate::amateras_platform::resolver::{
    core::LookupContext,
    windows_package::{package_full_name, package_member},
};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};

pub const EXIT_WAIT_SECONDS: u64 = 15;
pub const RESTART_TIMEOUT_SECONDS: u64 = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageGateway {
    pub pid: u32,
    pub started: u64,
    pub profile: String,
    pub home: PathBuf,
    pub sessions_only: bool,
    pub idle_exit: bool,
}

pub fn package_gateways(
    processes: &[PackageGateway],
    own_package: &str,
    exe_of: impl Fn(u32) -> Option<String>,
    context: &LookupContext,
) -> Vec<PackageGateway> {
    let mut seen = BTreeSet::new();
    processes
        .iter()
        .filter(|p| {
            p.pid != 0
                && p.started != 0
                && p.home.is_absolute()
                && exe_of(p.pid)
                    .and_then(|exe| package_full_name(&exe, context))
                    .is_some_and(|name| name.eq_ignore_ascii_case(own_package))
                && seen.insert(p.pid)
        })
        .cloned()
        .collect()
}

pub fn package_processes(
    processes: &[(u32, String)],
    own_package: &str,
    current_pid: u32,
    owner_pid: u32,
    parents: &[u32],
    context: &LookupContext,
) -> Vec<(u32, String)> {
    let mut skip = BTreeSet::from([current_pid, owner_pid]);
    if let Some(n) = parents.iter().position(|pid| *pid == owner_pid) {
        skip.extend(parents[..n].iter().copied());
    }
    let member = |exe: &str| {
        package_member(exe, context)
            .map(|(_, pkg, file)| (pkg.to_ascii_lowercase(), file.to_ascii_lowercase()))
    };
    let owner = processes
        .iter()
        .find(|(pid, _)| *pid == owner_pid)
        .and_then(|(_, exe)| member(exe));
    processes
        .iter()
        .filter_map(|(pid, exe)| {
            if skip.contains(pid) {
                return None;
            }
            let key = member(exe)?;
            if !key.0.eq_ignore_ascii_case(own_package) || owner.as_ref() == Some(&key) {
                return None;
            }
            Some((*pid, key.1.rsplit(['\\', '/']).next()?.to_owned()))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseAck {
    Pausing(usize),
    AlreadyStopping(usize),
    Rejected,
    Ambiguous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelAck {
    Cancelled,
    PlanRestored,
    NotPaused,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    Same,
    Exited,
    Replaced,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub gateway: PackageGateway,
    pub paused: bool,
    pub waiting_on: usize,
}

#[derive(Clone)]
pub struct Record {
    pub owner_pid: u32,
    pub package: String,
    pub fence: String,
    pub marker_pending: bool,
    pub gateways: Vec<Entry>,
}

pub trait Host {
    /// Check ownership of the process, package, private record path and exact
    /// operation. Reject a new pause if an earlier record is unresolved.
    fn authorize(&self, owner: u32, package: &str, action: &str) -> bool;
    fn claim(&mut self, owner: u32) -> Result<String, String>;
    fn withdraw_if_owned(&mut self, fence: &str) -> Result<bool, String>;
    fn save_atomically(&mut self, record: &Record) -> Result<(), String>;
    fn clear_if_matches(&mut self, fence: &str) -> Result<(), String>;
    /// Check package, profile, PID and process creation time immediately before
    /// each request. The receiver must also validate those identifiers.
    fn identity(&self, package: &str, gateway: &PackageGateway) -> Identity;
    fn pause(&mut self, gateway: &PackageGateway, fence: &str) -> PauseAck;
    fn wait_release(&mut self, package: &str, owner: u32, budget: Duration)
        -> Result<bool, String>;
    fn cancel(&mut self, gateway: &PackageGateway, fence: &str) -> CancelAck;
    fn wait_exit(&mut self, gateway: &PackageGateway, budget: Duration) -> Identity;
    /// Require separate restart permission. Never replace a running gateway.
    fn restart_if_absent(&mut self, gateway: &PackageGateway, timeout: Duration) -> bool;
}

pub fn pause(
    host: &mut impl Host,
    owner: u32,
    package: &str,
    gateways: &[PackageGateway],
    wait: Duration,
) -> Result<(Record, Option<bool>), String> {
    let start = Instant::now();
    if owner == 0 || package.trim().is_empty() || !host.authorize(owner, package, "pause") {
        return Err("package pause not authorized".into());
    }
    let fence = host.claim(owner)?;
    if fence.is_empty() {
        return Err("update marker unavailable".into());
    }
    let mut record = Record {
        owner_pid: owner,
        package: package.to_owned(),
        fence,
        marker_pending: true,
        gateways: vec![],
    };
    if let Err(e) = host.save_atomically(&record) {
        if !host.withdraw_if_owned(&record.fence)? {
            return Err("pause record failed and marker remains".into());
        }
        return Err(e);
    }
    let mut seen = BTreeSet::new();
    for g in gateways {
        if g.pid == 0
            || g.pid == owner
            || g.started == 0
            || !g.home.is_absolute()
            || !seen.insert(g.pid)
            || host.identity(package, g) != Identity::Same
        {
            continue;
        }
        record.gateways.push(Entry {
            gateway: g.clone(),
            paused: false,
            waiting_on: 0,
        });
        host.save_atomically(&record)?;
        match host.pause(g, &record.fence) {
            PauseAck::Pausing(count) | PauseAck::AlreadyStopping(count) => {
                if let Some(entry) = record.gateways.last_mut() {
                    entry.paused = true;
                    entry.waiting_on = count;
                }
            }
            PauseAck::Rejected => {
                record.gateways.pop();
            }
            PauseAck::Ambiguous => continue,
        }
        host.save_atomically(&record)?;
    }
    let exited = if wait.is_zero() {
        None
    } else {
        Some(host.wait_release(package, owner, wait.saturating_sub(start.elapsed()))?)
    };
    Ok((record, exited))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub pid: u32,
    pub ack: CancelAck,
    pub restarted: bool,
}

pub fn cancel(host: &mut impl Host, record: &mut Record) -> Result<Vec<Outcome>, String> {
    if record.fence.is_empty()
        || record.owner_pid == 0
        || record.package.is_empty()
        || !host.authorize(record.owner_pid, &record.package, "cancel")
    {
        return Err("package cancellation not authorized".into());
    }
    let mut next = record.clone();
    if next.marker_pending {
        next.marker_pending = !host.withdraw_if_owned(&record.fence)?;
    }
    let mut outcomes = Vec::new();
    let mut waiting = Vec::new();
    for entry in &record.gateways {
        let g = &entry.gateway;
        let ack = if g.pid != 0
            && g.started != 0
            && g.home.is_absolute()
            && g.pid != record.owner_pid
            && host.identity(&record.package, g) == Identity::Same
        {
            host.cancel(g, &record.fence)
        } else {
            CancelAck::Unknown
        };
        outcomes.push(Outcome {
            pid: g.pid,
            ack,
            restarted: false,
        });
    }
    for (entry, outcome) in record.gateways.iter().zip(&mut outcomes) {
        if outcome.ack != CancelAck::Unknown {
            continue;
        }
        let g = &entry.gateway;
        if !next.marker_pending
            && entry.paused
            && g.pid != 0
            && g.pid != record.owner_pid
            && g.started != 0
            && g.home.is_absolute()
            && host.authorize(record.owner_pid, &record.package, "restart")
            && matches!(
                host.identity(&record.package, g),
                Identity::Same | Identity::Exited
            )
            && host.wait_exit(g, Duration::from_secs(EXIT_WAIT_SECONDS)) == Identity::Exited
            && host.identity(&record.package, g) == Identity::Exited
        {
            outcome.restarted =
                host.restart_if_absent(g, Duration::from_secs(RESTART_TIMEOUT_SECONDS));
        }
        if !outcome.restarted {
            waiting.push(entry.clone());
        }
    }
    next.gateways = waiting;
    if next.marker_pending || !next.gateways.is_empty() {
        host.save_atomically(&next)?;
    } else {
        host.clear_if_matches(&record.fence)?;
    }
    *record = next;
    Ok(outcomes)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        idle_exit,
        paused,
        pid,
        sessions_only,
        started,
    }
    Record {
        argv,
        pid,
    }
    Result {
        fence,
    }
}

crate::native::inputs::required! {
    Entry {
        home,
        paused,
        pid,
        started,
        store_pause,
    }
    Outcome {
        cancelled,
        restarted,
    }
    Result {
        gateways,
        remaining,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        store_pause ["store_pause"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Ack {
        pausing_or_already_stopping ["pausing", "already_stopping"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ack {
        already_stopping,
        cancelled,
        not_paused,
        pausing,
        plan_restored,
        waiting_on || [],
    }
    Recorded {
        gateways,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_store_pause remove ["store_pause"] => null,
    }
    Recorded {
        pop_fence remove ["fence"] => null,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_paused ["paused"] => true,
        set_store_pause ["store_pause"],
        set_waiting_on ["waiting_on"],
    }
    Outcome {
        set_plan_restored ["plan_restored"] => true,
        set_restarted ["restarted"],
    }
    Result {
        set_all_exited ["all_exited"],
        set_fence ["fence"],
        set_remaining ["remaining"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_idle_exit ["idle_exit"] truthy,
        has_sessions_only ["sessions_only"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_to_current_package_and_exclude_owner_chain() {
        let ctx = LookupContext::default();
        let exe = |name: &str| format!(r"C:\WindowsApps\Agent_1_x64__publisher\{name}.exe");
        let list = vec![
            (1, exe("owner")),
            (2, exe("parent")),
            (3, exe("diagnostic")),
            (4, exe("gateway")),
        ];
        assert_eq!(
            package_processes(&list, "agent_1_x64__publisher", 3, 1, &[2, 1], &ctx),
            vec![(4, "gateway.exe".to_owned())]
        );
    }

    struct Fake;
    impl Host for Fake {
        fn authorize(&self, _: u32, _: &str, _: &str) -> bool {
            true
        }
        fn claim(&mut self, _: u32) -> Result<String, String> {
            Ok("attempt".into())
        }
        fn withdraw_if_owned(&mut self, _: &str) -> Result<bool, String> {
            Ok(true)
        }
        fn save_atomically(&mut self, _: &Record) -> Result<(), String> {
            Ok(())
        }
        fn clear_if_matches(&mut self, _: &str) -> Result<(), String> {
            panic!("still unresolved")
        }
        fn identity(&self, _: &str, _: &PackageGateway) -> Identity {
            Identity::Replaced
        }
        fn pause(&mut self, _: &PackageGateway, _: &str) -> PauseAck {
            panic!()
        }
        fn wait_release(&mut self, _: &str, _: u32, _: Duration) -> Result<bool, String> {
            panic!()
        }
        fn cancel(&mut self, _: &PackageGateway, _: &str) -> CancelAck {
            panic!("replacement")
        }
        fn wait_exit(&mut self, _: &PackageGateway, _: Duration) -> Identity {
            panic!("replacement")
        }
        fn restart_if_absent(&mut self, _: &PackageGateway, _: Duration) -> bool {
            panic!("replacement")
        }
    }

    #[test]
    fn pid_reuse_cannot_cancel_replacement() {
        let gateway = PackageGateway {
            pid: 2,
            started: 3,
            profile: "test".into(),
            home: std::env::temp_dir(),
            sessions_only: false,
            idle_exit: false,
        };
        let mut record = Record {
            owner_pid: 1,
            package: "app".into(),
            fence: "attempt".into(),
            marker_pending: true,
            gateways: vec![Entry {
                gateway,
                paused: true,
                waiting_on: 0,
            }],
        };
        let outcomes = cancel(&mut Fake, &mut record).unwrap();
        assert!(!outcomes[0].restarted);
        assert_eq!(record.gateways.len(), 1);
        assert!(!record.marker_pending);
    }
}
