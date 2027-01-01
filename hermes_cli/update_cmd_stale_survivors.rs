//! Reconcile a scoped fleet after an explicit local upgrade.
use serde_json::Value;
use std::{collections::BTreeSet, time::Duration};

pub struct SystemUnit<'a> {
    pub service: &'a str,
    pub home: &'a str,
    pub current: bool,
    pub installed: &'a [String],
    pub expected: &'a [String],
}

pub fn stale_system_unit_home<'a>(
    name: &str,
    scope: &str,
    committed: bool,
    unit: &SystemUnit<'a>,
) -> Option<&'a str> {
    (scope == "system"
        && name == unit.service
        && !committed
        && !unit.current
        && !unit.installed.is_empty()
        && !unit.expected.is_empty()
        && unit.installed != unit.expected)
        .then_some(unit.home)
}

pub fn warn_stale_system_unit_left_running(service: &str, home: &str) -> String {
    let selector = if home.is_empty() {
        String::new()
    } else {
        format!("env AMATERAS_HOME='{}' ", home.replace('\'', "'\\''"))
    };
    format!("{service} uses a different launcher. Refresh it as root with sudo {selector}amateras gateway restart --system")
}

fn protected(group: Option<&str>, units: &BTreeSet<String>) -> bool {
    if units.is_empty() {
        return false;
    }
    let Some(group) = group else { return true };
    !group.contains("/user@")
        && group.split('/').any(|part| {
            part.strip_suffix(".service")
                .is_some_and(|name| units.contains(name))
        })
}

fn pid_of(row: &Value) -> Option<u32> {
    u32::try_from(row["pid"].as_u64()?).ok().filter(|p| *p > 0)
}

pub fn stale_fleet_survivor_pids(fleet: &[Value], signalled: &BTreeSet<u32>) -> Vec<u32> {
    let mut seen = signalled.clone();
    fleet
        .iter()
        .filter(|row| row["state"] == "stale")
        .filter_map(pid_of)
        .filter(|pid| seen.insert(*pid))
        .collect()
}

#[derive(Default)]
pub struct Restart {
    pub left_running_units: BTreeSet<String>,
    pub killed_pids: BTreeSet<u32>,
    pub stopped_unmapped_pids: BTreeSet<u32>,
    pub pending: Vec<(u32, u64, bool)>,
    pub failed: Vec<u32>,
}

pub trait Fleet {
    fn cgroup(&self, pid: u32) -> Option<String>;
    fn isolated_kept_live(&self, pid: u32) -> bool;
    fn supervised(&self, pid: u32) -> bool;
    fn birth(&self, pid: u32) -> Option<u64>;
    /// Verify the authorized process identity immediately before dispatch.
    fn drain(
        &mut self,
        pid: u32,
        birth: u64,
        budget: Duration,
        label: &str,
    ) -> std::io::Result<bool>;
}

pub fn signal_stale_fleet_survivors(
    rows: &[Value],
    restart: &mut Restart,
    budget: Duration,
    host: &mut impl Fleet,
) -> Vec<u32> {
    let mut stopped = Vec::new();
    for pid in stale_fleet_survivor_pids(rows, &restart.killed_pids) {
        if host.isolated_kept_live(pid)
            || protected(host.cgroup(pid).as_deref(), &restart.left_running_units)
        {
            continue;
        }
        let Some(birth) = host.birth(pid) else {
            restart.failed.push(pid);
            continue;
        };
        let supervised = host.supervised(pid);
        let profile = rows
            .iter()
            .find(|row| pid_of(row) == Some(pid))
            .and_then(|row| row["profile"].as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("gateway");
        let label = format!("{profile} (PID {pid})");
        match host.drain(pid, birth, budget, &label) {
            Ok(true) => {
                stopped.push(pid);
                restart.killed_pids.insert(pid);
                if !supervised {
                    restart.stopped_unmapped_pids.insert(pid);
                }
            }
            Ok(false) => restart.pending.push((pid, birth, supervised)),
            Err(_) => restart.failed.push(pid),
        }
    }
    stopped
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        pid,
        profile || "gateway",
        state,
    }
}

crate::native::inputs::checks! {
    Row {
        state_is_stale ["state"] eq => "stale",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_unhandled_stale_processes_are_considered() {
        let rows = [
            json!({"state":"stale","pid":5}),
            json!({"state":"stale","pid":5}),
            json!({"state":"active","pid":7}),
            json!({"state":"stale","pid":9}),
            json!({"state":"stale","pid":-1}),
        ];
        assert_eq!(stale_fleet_survivor_pids(&rows, &BTreeSet::from([9])), [5]);
        let units = BTreeSet::from(["agent".to_owned()]);
        assert!(protected(None, &units));
        assert!(protected(Some("/system.slice/agent.service"), &units));
        assert!(!protected(Some("/user@50.service/agent.service"), &units));
    }
}
