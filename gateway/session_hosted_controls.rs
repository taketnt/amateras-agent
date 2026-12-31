//! Explicit retry and discard under room, task and lease fences.
use super::{
    hosted_room_driver::{CancelPhase, Requeue},
    session_contract::{AuthorityRefusal, SessionActor},
    session_controls::{denied, invalid, text, ControlResult},
    session_hosted_service::{fault, task_member_id, CanonicalHostedRoomService},
};
use crate::persistence::gateway::hosted_rooms::*;
use serde_json::{json, Value};

pub enum Probe {
    /// Every previously recorded home has confirmed no concurrent execution.
    Idle,
    Active,
    Unknown,
    Settled(Value),
    PeerClosed,
    PeerRetried(Value),
    Discarded,
}
fn stale() -> AuthorityRefusal {
    AuthorityRefusal::new("stale_generation")
}
pub fn attempt_actions(task: &Value, peer: bool) -> ControlResult<Vec<Value>> {
    let actions: &[&str] = match (task["status"].as_str(), peer) {
        (Some("indeterminate"), false) => &["discard"],
        (Some("deferred"), false) => &["retry"],
        (Some("deferred"), true) => &["retry", "discard"],
        _ => return Ok(vec![]),
    };
    let member = task_member_id(task)?;
    Ok(actions
        .iter()
        .map(|a| {
            json!({"action":a,"member_id":member,"task_id":task["identity"]["task_id"],
        "execution_generation":task["execution_generation"]})
        })
        .collect())
}
impl CanonicalHostedRoomService<'_> {
    pub fn control_room_task(
        &self,
        actor: &SessionActor,
        lease: &DriverLease,
        op: &str,
        p: &Value,
        now: f64,
        probe: impl FnOnce(&str, bool, &Value) -> ControlResult<Probe>,
    ) -> ControlResult {
        let room = text(&p["room_id"])?;
        let member = text(&p["member_id"])?;
        let task = text(&p["task_id"])?;
        let execution = p["execution_generation"]
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or_else(invalid)?;
        if !matches!(op, "retry" | "discard") || !now.is_finite() {
            return Err(invalid());
        }
        let state = self.authorize_room(actor, room, "session:control")?;
        if lease.room_id != room
            || lease.gateway_id != self.gateway
            || state["authority_epoch"] != lease.authority_epoch
            || lease.expires_at <= now
        {
            return Err(stale());
        }
        let load = || {
            self.rooms
                .task_by_id(room, task)
                .map_err(fault)?
                .map(Value::Object)
                .ok_or_else(stale)
        };
        let current = load()?;
        if current["execution_generation"] != execution || task_member_id(&current)? != member {
            return Err(stale());
        }
        let seat = state["members"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| {
                m["member_id"] == member && m["profile"] == current["payload"]["target_profile"]
            })
            .ok_or_else(denied)?;
        let peer = seat["target"].get("kind").is_some_and(|v| v != "local");
        let cancel_id = format!("discard:{execution}");
        if op == "discard" && current["status"] == "cancelled" && current["cancel_id"] == cancel_id
        {
            return Ok(current);
        }
        if op == "retry" && current["status"] == "indeterminate" {
            return Err(AuthorityRefusal::new("unknown_execution"));
        }
        if !attempt_actions(&current, peer)?
            .iter()
            .any(|v| v["action"] == op)
        {
            return Err(stale());
        }
        let key = &current["identity"];
        let identity =
            HostedTaskIdentity::new(room, task, text(&key["thread_id"])?, text(&key["turn_id"])?)
                .map_err(fault)?;
        let cancel = current["cancel_generation"].as_i64().ok_or_else(stale)?;
        let answer = probe(op, peer, &current)?;
        if self.owned(room)? != state {
            return Err(stale());
        }
        if let Probe::PeerRetried(v) = &answer {
            if peer && op == "retry" {
                return Ok(v.clone());
            }
            return Err(denied());
        }
        let after = load()?;
        if let Probe::Settled(receipt) = &answer {
            if op == "retry"
                && !peer
                && after["execution_generation"] == execution
                && after["identity"] == current["identity"]
                && matches!(after["status"].as_str(), Some("settled" | "failed"))
                && after["settlement_id"] == receipt["settlement_id"]
                && receipt["settlement_id"].is_string()
            {
                return Ok(after);
            }
        }
        if after != current {
            return Err(stale());
        }
        let result = match answer {
            Probe::Active => return Err(AuthorityRefusal::new("session_busy")),
            Probe::Idle if !peer && op == "retry" => {
                self.rooms
                    .requeue(&identity, lease, execution, cancel, Requeue::Deferred, now)
            }
            Probe::PeerClosed if peer => {
                self.rooms
                    .cancel_task(&identity, &cancel_id, cancel, CancelPhase::Cancel, now)
            }
            Probe::Discarded if !peer && op == "discard" => self
                .rooms
                .store
                .resolve_indeterminate_cancellation(ResolveIndeterminateCancellationRequest {
                    identity: &identity,
                    lease,
                    placement: self.rooms.placement,
                    expected_execution_generation: execution,
                    expected_cancel_generation: cancel,
                    cancel_id: &cancel_id,
                    now: Some(now),
                }),
            Probe::Settled(receipt) if !peer && op == "discard" => {
                if receipt["execution_generation"] != execution || receipt["task_id"] != task {
                    return Err(stale());
                }
                let status = match receipt["status"].as_str() {
                    Some("settled") => TerminalStatus::Settled,
                    Some("failed") => TerminalStatus::Failed,
                    _ => return Err(stale()),
                };
                self.rooms
                    .resolve_indeterminate_task(ResolveIndeterminateTaskRequest {
                        identity: &identity,
                        lease,
                        placement: self.rooms.placement,
                        expected_execution_generation: execution,
                        expected_cancel_generation: cancel,
                        settlement_id: text(&receipt["settlement_id"])?,
                        status,
                        result: &receipt,
                        now: Some(now),
                    })
            }
            _ => return Err(AuthorityRefusal::new("unknown_execution")),
        };
        result.map(Value::Object).map_err(fault)
    }
}

pub fn matches_grant_errors(value: &str) -> bool {
    matches!(
        value,
        "invalid_room_grant" | "room_reauthorization_required"
    )
}
