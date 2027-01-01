//! Explicit pause protocol. Hosts own authorization, supervisor access and durable journals.
use super::{
    update_cmd_fleet::gateway_drain_budget, update_cmd_force_stop::force_stop_one,
    update_cmd_pause_gate::Token,
};
use std::{collections::BTreeSet, time::Duration};

pub const STOP_TIMEOUT_S: u64 = 120;
pub const READY_TIMEOUT_S: u64 = 30;

pub fn inside(cgroup: Option<&str>, unit: Option<&str>) -> bool {
    match (cgroup, unit) {
        (Some(path), Some(parent)) if !path.is_empty() && !parent.is_empty() => {
            path == parent || path.starts_with(&format!("{}/", parent.trim_end_matches('/')))
        }
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub profile: String,
    pub pid: u32,
    pub birth: u64,
    pub supervisor: Option<String>,
    pub isolated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Drain,
    Stop,
    ForcePause,
    Escalate,
    CancelDrain,
    Resume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    StopSent,
    Paused,
    Pending,
    ResumeSent,
    Ready,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    Same,
    Gone,
    Replacement,
    Unknown,
}

pub trait Host {
    /// Require a local installation match. Exclude self, ancestors and unrelated supervisors.
    fn authorized(&self, target: &Target, action: Action) -> bool;
    fn observe(&self, target: &Target) -> Observation;
    fn checkpoint(&mut self, pause_id: &str, target: &Target, state: State) -> Result<(), String>;
    /// Atomically recheck authorization and birth before dispatch. Resume additionally
    /// requires confirmed absence of any other owner for this profile.
    fn dispatch(&mut self, target: &Target, action: Action) -> Result<(), String>;
    fn wait(&mut self, target: &Target, limit: Duration) -> Observation;
    fn stop_job_settled(&mut self, target: &Target, limit: Duration) -> bool;
    fn ready(&mut self, target: &Target, limit: Duration) -> bool;
}

pub(super) fn checked(host: &mut impl Host, target: &Target, action: Action) -> Result<(), String> {
    let expected = if action == Action::Resume {
        Observation::Gone
    } else {
        Observation::Same
    };
    if target.pid <= 1
        || target.birth == 0
        || target.profile.trim().is_empty()
        || !host.authorized(target, action)
        || host.observe(target) != expected
    {
        return Err("gateway ownership or authorization changed".into());
    }
    host.dispatch(target, action)
}

pub struct Pause {
    pub gate: Token,
    force: bool,
    records: Vec<(Target, State)>,
}

pub fn arm_pause(id: &str, no_gateway_restart: bool, force: bool) -> Option<Pause> {
    if no_gateway_restart || id.trim().is_empty() {
        return None;
    }
    Some(Pause {
        gate: Token {
            pause_id: id.into(),
            ..Token::default()
        },
        force,
        records: Vec::new(),
    })
}

impl Pause {
    pub fn gateways_paused(&self) -> bool {
        !self.records.is_empty()
            && self
                .records
                .iter()
                .all(|(_, state)| *state == State::Paused)
    }

    pub fn left_pending(&self) -> impl Iterator<Item = &Target> {
        self.records.iter().filter_map(|(target, state)| {
            (!matches!(state, State::Ready | State::Cancelled)).then_some(target)
        })
    }

    pub fn pause_at_commit_point(
        &mut self,
        targets: &[Target],
        drain_seconds: Option<f64>,
        host: &mut impl Host,
    ) -> Result<(), String> {
        let requested = if self.force {
            Action::ForcePause
        } else {
            Action::Drain
        };
        let mut seen = BTreeSet::new();
        let mut homes = BTreeSet::new();
        if !self.records.is_empty() || self.gate.pause_id.is_empty() {
            return Err("pause already attempted or missing identity".into());
        }
        for t in targets {
            if t.pid <= 1
                || t.birth == 0
                || t.profile.trim().is_empty()
                || !seen.insert(t.pid)
                || !homes.insert(t.profile.as_str())
                || !host.authorized(t, requested)
                || host.observe(t) != Observation::Same
            {
                return Err("unverified or conflicting gateway target".into());
            }
        }
        for t in targets {
            if let Err(e) = self.stop_one(t, drain_seconds, host) {
                let failures = self.resume_paused_set(host);
                return Err(if failures.is_empty() {
                    e
                } else {
                    format!("{e}; recovery pending")
                });
            }
        }
        Ok(())
    }

    fn stop_one(
        &mut self,
        t: &Target,
        seconds: Option<f64>,
        host: &mut impl Host,
    ) -> Result<(), String> {
        host.checkpoint(&self.gate.pause_id, t, State::StopSent)?;
        self.records.push((t.clone(), State::StopSent));
        let result = if self.force {
            force_stop_one(host, t)
        } else {
            checked(host, t, Action::Drain).and_then(|_| {
                match host.wait(t, gateway_drain_budget(seconds)) {
                    Observation::Gone
                        if host.stop_job_settled(t, Duration::from_secs(STOP_TIMEOUT_S)) =>
                    {
                        Ok(())
                    }
                    Observation::Same => {
                        if checked(host, t, Action::CancelDrain).is_ok() {
                            host.checkpoint(&self.gate.pause_id, t, State::Cancelled)?;
                            self.records.last_mut().unwrap().1 = State::Cancelled;
                        }
                        Err("gateway still draining".into())
                    }
                    _ => Err("gateway stop unsettled".into()),
                }
            })
        };
        if self.records.last().unwrap().1 != State::Cancelled {
            let state = if result.is_ok() {
                State::Paused
            } else {
                State::Pending
            };
            self.records.last_mut().unwrap().1 = state;
            host.checkpoint(&self.gate.pause_id, t, state)?;
        }
        result
    }

    pub fn resume_paused_set(&mut self, host: &mut impl Host) -> Vec<String> {
        let mut failures = vec![];
        for (target, state) in self.records.iter_mut().rev() {
            if matches!(*state, State::Ready | State::Cancelled) {
                continue;
            }
            let result = (|| -> Result<(), String> {
                if *state == State::Paused {
                    if host.observe(target) != Observation::Gone {
                        return Err("cannot prove owner absence".into());
                    }
                    host.checkpoint(&self.gate.pause_id, target, State::ResumeSent)?;
                    *state = State::ResumeSent;
                    checked(host, target, Action::Resume)?;
                }
                if *state != State::ResumeSent
                    || !host.ready(target, Duration::from_secs(READY_TIMEOUT_S))
                {
                    return Err("unconfirmed recovery".into());
                }
                host.checkpoint(&self.gate.pause_id, target, State::Ready)?;
                *state = State::Ready;
                Ok(())
            })();
            if result.is_err() {
                failures.push(target.profile.clone());
            }
        }
        failures
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("XPC_SERVICE_NAME", InputType::Text, None)]
};

crate::native::failure::named! {
    PauseRefused: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        argv,
        ct,
        home,
        isolated_owner ["_isolated_owner"],
        kind,
        label,
        pause_adopted ["_pause_adopted"],
        pause_owned ["_pause_owned"] => true,
        pid,
        profile,
        scope,
        unit,
    }
    Job {
        home,
    }
    Record {
        kind,
        start_time,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Unit {
        cgroup,
        ct,
        kind,
    }
}

crate::native::inputs::required! {
    Active {
        unmapped,
    }
    BadEntry {
        pid,
    }
    Draining {
        posix_units,
        unmapped,
    }
    Entry {
        argv,
        ct,
        home,
        label,
        pid,
        profile,
        scope,
        unit,
    }
    ExitedSubset {
        posix_units,
        unmapped,
    }
    Job {
        domain,
        home,
        label,
        pid,
        plist,
    }
    Stored {
        labels,
        pids,
        profiles,
        unit_pids,
        units,
    }
    Unit {
        cgroup,
        pid,
        scope,
        unit,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Identity {
        listener_pid ["listener_pid"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Active {
        posix_units_or_unmapped ["posix_units", "unmapped"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ack {
        adopted_existing,
        already_stopping,
        cancelled,
        pausing,
        pid,
        plan_restored,
    }
    Active {
        posix_stopped,
        resume_deferred,
    }
    Before {
        identities || {},
        pause_id,
    }
    ExitedSubset {
        posix_units || [],
        resume_deferred,
        unmapped || [],
    }
    Identity {
        api_origin,
        pid,
        state,
    }
    Owner {
        instance_id,
        listener_pid,
    }
    Saved {
        labels,
        pids,
        profiles,
        unit_pids,
        units,
    }
}

crate::native::inputs::edits! {
    Active {
        pop_kept_isolated_owners remove ["kept_isolated_owners"] => null,
        pop_swap_committed remove ["swap_committed"] => null,
    }
    Stored {
        setdefault_profiles insert ["profiles"] => [],
        setdefault_unit_pids insert ["unit_pids"] => [],
    }
}

crate::native::inputs::assign! {
    Active {
        set_posix_stopped ["posix_stopped"] => false,
        set_posix_units ["posix_units"],
        set_resume_needed ["resume_needed"] => false,
        set_unmapped ["unmapped"],
        set_unmapped_pids ["unmapped_pids"],
    }
    Candidate {
        set_listener_instance_id ["_listener_instance_id"],
        set_listener_pid ["_listener_pid"],
    }
    Entry {
        set_ct ["ct"],
        set_isolated_owner ["_isolated_owner"] => true,
        set_listener_pid ["_listener_pid"],
        set_listener_switched ["_listener_switched"] => true,
        set_pause_adopted ["_pause_adopted"],
        set_pause_owned ["_pause_owned"],
    }
    Unit {
        set_stop_unsettled ["stop_unsettled"] => true,
    }
}

crate::native::inputs::checks! {
    Ack {
        cancelled_is_true ["cancelled"] eq => true,
        has_adopted_existing ["adopted_existing"] truthy,
        has_already_stopping ["already_stopping"] truthy,
        has_pausing ["pausing"] truthy,
        plan_restored_is_true ["plan_restored"] eq => true,
    }
    Active {
        has_posix_stopped ["posix_stopped"] truthy,
        has_posix_units ["posix_units"] truthy,
        has_resume_deferred ["resume_deferred"] truthy,
        has_unmapped ["unmapped"] truthy,
    }
    Entry {
        ct_is_not_null ["ct"] ne => null,
        has_argv ["argv"] truthy,
        has_home ["home"] truthy,
        has_isolated_owner ["_isolated_owner"] truthy,
        has_kind ["kind"] truthy,
        has_label ["label"] truthy,
        has_pause_adopted ["_pause_adopted"] truthy,
        has_pid ["pid"] truthy,
        has_scope ["scope"] truthy,
        has_unit ["unit"] truthy,
        kind_is_launchd ["kind"] eq => "launchd",
        kind_is_systemd ["kind"] eq => "systemd",
    }
    ExitedSubset {
        has_resume_deferred ["resume_deferred"] truthy,
    }
    Identity {
        state_is_not_draining ["state"] ne => "draining",
        state_is_not_starting ["state"] ne => "starting",
    }
    Unit {
        kind_is_systemd ["kind"] eq => "systemd",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn component_boundaries() {
        assert!(inside(Some("/gateway/a"), Some("/gateway")));
        assert!(!inside(Some("/gateway-b"), Some("/gateway")));
        assert!(arm_pause("id", true, true).is_none());
    }
}
