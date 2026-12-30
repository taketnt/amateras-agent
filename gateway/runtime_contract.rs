//! Gateway launch decisions independent of platform probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeState {
    Absent,
    Starting,
    Ready,
    Draining,
    Incompatible,
    Inaccessible,
    Conflict,
}
pub struct RuntimeObservation {
    pub state: RuntimeState,
    pub installed_service: bool,
    pub service_may_start: bool,
    pub update_paused: bool,
}
pub fn next_start_action(obs: &RuntimeObservation) -> &'static str {
    if obs.update_paused {
        return "wait-update";
    }
    match obs.state {
        RuntimeState::Ready => "attach",
        RuntimeState::Starting | RuntimeState::Draining => "wait-owner",
        RuntimeState::Incompatible => "reject-version",
        RuntimeState::Inaccessible => "reject-access",
        RuntimeState::Conflict => "reject-conflict",
        RuntimeState::Absent if obs.service_may_start => "wait-service",
        RuntimeState::Absent if obs.installed_service => "start-service",
        RuntimeState::Absent => "spawn-unmanaged",
    }
}

#[test]
fn update_pause_precedes_every_owner_and_service_state() {
    use RuntimeState::*;
    for (state, action) in [
        (Absent, "wait-service"),
        (Starting, "wait-owner"),
        (Ready, "attach"),
        (Draining, "wait-owner"),
        (Incompatible, "reject-version"),
        (Inaccessible, "reject-access"),
        (Conflict, "reject-conflict"),
    ] {
        let mut obs = RuntimeObservation {
            state,
            installed_service: true,
            service_may_start: true,
            update_paused: true,
        };
        assert_eq!(next_start_action(&obs), "wait-update");
        obs.update_paused = false;
        assert_eq!(next_start_action(&obs), action);
        if state == Absent {
            obs.service_may_start = false;
            assert_eq!(next_start_action(&obs), "start-service");
            obs.installed_service = false;
            assert_eq!(next_start_action(&obs), "spawn-unmanaged");
        }
    }
}
