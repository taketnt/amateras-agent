//! Per-session activity. Exclusive mutation keeps liveness claims and heartbeat labels consistent.
use crate::persistence::{
    conversation::sessions::{
        bound_activity_description, normalize_activity_provenance, SessionRepository,
        TouchActivityOptions,
    },
    core::identity::SessionId,
};

pub const SESSION_ACTIVITY_HEARTBEAT_MIN_INTERVAL_SECONDS: f64 = 60.0;

#[derive(Default, Debug, Clone)]
pub struct ActivityTracking {
    pub generation: u64,
    pub last_activity_at: Option<f64>,
    pub description: String,
    pub provenance: Option<String>,
    pub turn_started_at: Option<f64>,
    pub abort_claim: Option<u64>,
    persisted_at: Option<f64>,
}

impl ActivityTracking {
    pub fn start_turn_clock(&mut self, wall: f64) {
        self.turn_started_at = Some(wall);
        self.persisted_at = None;
    }

    pub fn reset_local_activity_labels(&mut self) {
        self.description.clear();
        self.provenance = Some("unknown".into());
        self.turn_started_at = None;
    }

    pub fn touch_activity(
        &mut self,
        description: &str,
        provenance: Option<&str>,
        wall: f64,
        force_persist: bool,
    ) {
        self.generation = self.generation.wrapping_add(1);
        self.last_activity_at = Some(wall);
        self.description = bound_activity_description(Some(description));
        let source = normalize_activity_provenance(provenance);
        self.provenance = Some(source.into());
        self.abort_claim = None;
        if force_persist
            || matches!(
                source,
                "agent.compression_timeout"
                    | "agent.compression_cooldown"
                    | "agent.compression_turnhold"
            )
        {
            self.persisted_at = None;
        }
    }

    /// Invoke on the host's persistence worker. Failed heartbeats are throttled too.
    pub fn persist_session_activity_if_due<R: SessionRepository>(
        &mut self,
        repo: &R,
        session: &SessionId,
        monotonic: f64,
    ) -> Result<bool, R::Error> {
        if session.0.is_empty()
            || self
                .persisted_at
                .is_some_and(|t| monotonic - t < SESSION_ACTIVITY_HEARTBEAT_MIN_INTERVAL_SECONDS)
        {
            return Ok(false);
        }
        self.persisted_at = Some(monotonic);
        repo.touch_activity(
            session.clone(),
            self.last_activity_at,
            TouchActivityOptions {
                description: Some(self.description.clone()),
                provenance: Some(normalize_activity_provenance(self.provenance.as_deref()).into()),
                turn_started_at: self.turn_started_at,
            },
        )?;
        Ok(true)
    }

    pub fn reset_activity_labels_after_turn<R: SessionRepository>(
        &mut self,
        repo: &R,
        session: &SessionId,
    ) -> Result<(), R::Error> {
        self.reset_local_activity_labels();
        if session.0.is_empty() {
            return Ok(());
        }
        repo.clear_activity_labels(session.clone())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};
