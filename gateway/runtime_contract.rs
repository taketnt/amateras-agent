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
