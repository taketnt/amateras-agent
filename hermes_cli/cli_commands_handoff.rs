//! Drive an explicitly requested handoff through the local coordination repository.
use super::cli_commands_session_tools::command_arg;
use crate::gateway::{
    handoff_target::{resolve_handoff_home, HandoffProfile},
    session_contract::{SessionActor, SessionRef},
    session_handoff,
};
use crate::persistence::authority::coordination::CoordinationRepository;
use serde_json::{json, Value};
use std::time::Duration;

pub trait LocalHandoff {
    /// Only set the suggested title when creating a missing session.
    fn ensure_session(
        &mut self,
        target: &SessionRef,
        suggested: &str,
    ) -> Result<Option<String>, &'static str>;
    fn elapsed(&self) -> Duration;
    fn wait(&mut self, delay: Duration) -> bool;
    fn notify(&mut self, event: &str, data: &Value);
    fn mark_handed_off(&mut self, target: &SessionRef);
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Failed,
    PendingTimeout,
    RunningTimeout,
    Interrupted,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Wait,
    PickedUp,
    Heartbeat,
    CancelPending,
    Finish(Outcome),
}

struct Watch {
    pending_until: Duration,
    running: Option<(Duration, Duration)>,
}

impl Watch {
    fn new(now: Duration) -> Self {
        Self {
            pending_until: now.saturating_add(Duration::from_secs(60)),
            running: None,
        }
    }

    fn observe(&mut self, state: &str, now: Duration) -> Step {
        match state {
            "completed" => return Step::Finish(Outcome::Completed),
            "failed" => return Step::Finish(Outcome::Failed),
            "running" if self.running.is_none() => {
                self.running = Some((
                    now.saturating_add(Duration::from_secs(900)),
                    now.saturating_add(Duration::from_secs(30)),
                ));
                return Step::PickedUp;
            }
            _ => {}
        }
        if let Some((deadline, heartbeat)) = &mut self.running {
            if now >= *deadline {
                return Step::Finish(Outcome::RunningTimeout);
            }
            if now >= *heartbeat {
                *heartbeat = now.saturating_add(Duration::from_secs(30));
                return Step::Heartbeat;
            }
        } else if now >= self.pending_until {
            return Step::CancelPending;
        }
        Step::Wait
    }
}

#[allow(clippy::too_many_arguments)]
pub fn handle_handoff_command<P: HandoffProfile>(
    command: &str,
    repo: &impl CoordinationRepository,
    profile: &P,
    actor: &SessionActor,
    target: &SessionRef,
    host: &mut impl LocalHandoff,
    busy: bool,
    home_name: impl FnOnce(&P::Home) -> String,
) -> Result<Outcome, &'static str> {
    let platform = command_arg(command).to_ascii_lowercase();
    if command.split_whitespace().next() != Some("/handoff")
        || !matches!(
            platform.as_str(),
            "slack" | "a2a" | "teams" | "google_chat" | "line"
        )
        || target.session_id.is_empty()
    {
        return Err("invalid handoff request");
    }
    actor
        .require(target, "session:control")
        .map_err(|_| "control denied")?;
    actor
        .require(target, "session:read")
        .map_err(|_| "read denied")?;
    if busy {
        return Err("session busy");
    }
    resolve_handoff_home(profile, &platform).map_err(|e| e.reason)?;
    let short: String = target.session_id.chars().take(8).collect();
    let title = host
        .ensure_session(target, &format!("handoff-{short}"))?
        .filter(|s| !s.is_empty())
        .unwrap_or(short);
    let mut queued = session_handoff::request(
        repo,
        profile,
        actor,
        target,
        &json!({"platform":platform}),
        busy,
        home_name,
    )
    .map_err(|_| "handoff refused")?;
    queued["title"] = Value::String(title);
    host.notify("queued", &queued);
    let mut watch = Watch::new(host.elapsed());
    let mut recovered = None;
    loop {
        let row = recovered
            .take()
            .or_else(|| session_handoff::state(repo, actor, target, &json!({})).ok())
            .unwrap_or_default();
        if row["platform"]
            .as_str()
            .is_some_and(|p| !p.is_empty() && p != platform.as_str())
        {
            return Err("handoff destination changed");
        }
        match watch.observe(row["state"].as_str().unwrap_or("pending"), host.elapsed()) {
            Step::Finish(outcome) => {
                if outcome == Outcome::Completed {
                    host.mark_handed_off(target);
                }
                return Ok(outcome);
            }
            Step::PickedUp => host.notify("picked_up", &queued),
            Step::Heartbeat => host.notify("still_transferring", &queued),
            Step::CancelPending => {
                let result = session_handoff::fail(
                    repo,
                    actor,
                    target,
                    &json!({"error":"timed out waiting for gateway"}),
                )
                .ok();
                recovered = session_handoff::state(repo, actor, target, &json!({}))
                    .ok()
                    .or(result);
                if recovered
                    .as_ref()
                    .is_some_and(|r| matches!(r["state"].as_str(), Some("running" | "completed")))
                {
                    continue;
                }
                return Ok(Outcome::PendingTimeout);
            }
            Step::Wait => {}
        }
        if !host.wait(Duration::from_millis(500)) {
            return Ok(Outcome::Interrupted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_timeout_can_race_a_pickup() {
        let mut watch = Watch::new(Duration::ZERO);
        let boundary = Duration::from_secs(60);
        assert_eq!(watch.observe("pending", boundary), Step::CancelPending);
        assert_eq!(watch.observe("running", boundary), Step::PickedUp);
        assert_eq!(
            watch.observe("running", Duration::from_secs(90)),
            Step::Heartbeat
        );
        assert_eq!(
            watch.observe("completed", Duration::from_secs(960)),
            Step::Finish(Outcome::Completed)
        );
    }

    #[test]
    fn missing_poll_does_not_cancel_a_running_turn() {
        let mut watch = Watch::new(Duration::ZERO);
        watch.observe("running", Duration::ZERO);
        assert_eq!(
            watch.observe("", Duration::from_secs(900)),
            Step::Finish(Outcome::RunningTimeout)
        );
    }
}
