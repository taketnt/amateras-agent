//! Escalation policy for a previously journaled and explicitly authorized local update.
use super::update_cmd_posix_pause::{arm_pause, checked, Action, Host, Observation, Pause, Target};
use std::time::Duration;

pub const FORCE_KILL_AFTER_S: u64 = 12;
pub const SETTLE_S: u64 = 5;
pub const STOP_JOB_SETTLE_S: u64 = 30;

pub fn force_acknowledged(reply: &serde_json::Value) -> bool {
    reply["force"] == true && (reply["pausing"] == true || reply["already_stopping"] == true)
}

pub(super) fn force_stop_one(host: &mut impl Host, target: &Target) -> Result<(), String> {
    checked(host, target, Action::ForcePause)?;
    match host.wait(target, Duration::from_secs(FORCE_KILL_AFTER_S)) {
        Observation::Same => {
            checked(host, target, Action::Escalate)?;
            if host.wait(target, Duration::from_secs(SETTLE_S)) != Observation::Gone {
                return Err("gateway still running after escalation".into());
            }
        }
        Observation::Gone => {}
        _ => return Err("cannot confirm original gateway identity".into()),
    }
    if !host.stop_job_settled(target, Duration::from_secs(STOP_JOB_SETTLE_S)) {
        return Err("supervisor stop still in progress".into());
    }
    Ok(())
}

pub fn force_stop_gateways(
    id: &str,
    targets: &[Target],
    host: &mut impl Host,
) -> Result<Pause, String> {
    let mut pause = arm_pause(id, false, true).ok_or("missing pause identity")?;
    pause.pause_at_commit_point(targets, None, host)?;
    Ok(pause)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        ct,
        domain,
        home,
        kind,
        label,
        scope,
    }
    Record {
        host_start_time,
        pid,
        systemd_unit,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        active_work,
    }
}

crate::native::inputs::required! {
    Answer {
        active_work,
    }
    Entry {
        home,
        pid,
        scope,
        unit,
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
        force,
        pausing,
    }
}

crate::native::inputs::checks! {
    Ack {
        force_is_true ["force"] eq => true,
    }
    Entry {
        has_home ["home"] truthy,
        has_kind ["kind"] truthy,
        kind_is_systemd ["kind"] eq => "systemd",
    }
}

#[cfg(test)]
mod tests {
    use super::super::update_cmd_posix_pause::State;
    use super::*;

    struct Mock {
        live: Observation,
        actions: Vec<Action>,
        journal: Vec<State>,
        allow_escalate: bool,
    }

    impl Host for Mock {
        fn authorized(&self, _: &Target, action: Action) -> bool {
            self.allow_escalate || action != Action::Escalate
        }
        fn observe(&self, _: &Target) -> Observation {
            self.live
        }
        fn checkpoint(&mut self, _: &str, _: &Target, state: State) -> Result<(), String> {
            self.journal.push(state);
            Ok(())
        }
        fn dispatch(&mut self, _: &Target, action: Action) -> Result<(), String> {
            assert!(!self.journal.is_empty());
            self.actions.push(action);
            if action == Action::Escalate {
                self.live = Observation::Gone;
            }
            if action == Action::Resume {
                self.live = Observation::Replacement;
            }
            Ok(())
        }
        fn wait(&mut self, _: &Target, _: Duration) -> Observation {
            self.live
        }
        fn stop_job_settled(&mut self, _: &Target, _: Duration) -> bool {
            true
        }
        fn ready(&mut self, _: &Target, _: Duration) -> bool {
            self.live == Observation::Replacement
        }
    }

    fn target() -> Target {
        Target {
            pid: 42,
            birth: 10,
            profile: "default".into(),
            supervisor: None,
            isolated: false,
        }
    }

    #[test]
    fn checkpoint_before_stop_and_no_duplicate_restart() {
        let mut host = Mock {
            live: Observation::Same,
            actions: vec![],
            journal: vec![],
            allow_escalate: true,
        };
        let mut token = force_stop_gateways("id", &[target()], &mut host).unwrap();
        assert!(token.gateways_paused());
        assert!(token.resume_paused_set(&mut host).is_empty());
        assert!(token.resume_paused_set(&mut host).is_empty());
        assert_eq!(
            host.actions,
            [Action::ForcePause, Action::Escalate, Action::Resume]
        );
        assert_eq!(
            host.journal,
            [
                State::StopSent,
                State::Paused,
                State::ResumeSent,
                State::Ready
            ]
        );
    }

    #[test]
    fn denied_escalation_and_replaced_owners_are_left_alone() {
        let mut host = Mock {
            live: Observation::Same,
            actions: vec![],
            journal: vec![],
            allow_escalate: false,
        };
        assert!(force_stop_gateways("id", &[target()], &mut host).is_err());
        assert_eq!(host.actions, [Action::ForcePause]);
        host.live = Observation::Replacement;
        assert!(force_stop_gateways("next", &[target()], &mut host).is_err());
        assert_eq!(host.actions.len(), 1);
    }
}
