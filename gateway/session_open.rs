//! Per-session open gates. Coalesce only while an earlier delivery remains in flight.
use super::session_contract::SessionRef;
use crate::persistence::{
    authority::bindings::SessionBindingRepository, conversation::sessions::SessionRepository,
    core::identity::SessionId,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
pub fn reason(
    bindings: &impl SessionBindingRepository,
    sessions: &impl SessionRepository,
    session: &str,
) -> Result<&'static str, &'static str> {
    let id = SessionId::from(session);
    let target = bindings
        .receipt(&id)
        .ok()
        .and_then(|b| b.entry.get("session_id")?.as_str().map(SessionId::from))
        .unwrap_or(id);
    let row = sessions.get(target).map_err(|_| "storage_unavailable")?;
    Ok::<_, &'static str>(if row.is_some_and(|r| r.message_count > 0) {
        "resume"
    } else {
        "create"
    })
}
#[derive(Default)]
struct Delivery {
    token: std::sync::Arc<()>,
    in_flight: bool,
    unsettled: usize,
    opened: Option<(String, String)>,
}
#[derive(Default)]
pub struct Opens {
    pending: HashMap<SessionRef, VecDeque<Delivery>>,
}
pub struct Gate {
    target: SessionRef,
    token: std::sync::Arc<()>,
}
pub struct Hook {
    pub target: SessionRef,
    pub route: String,
    pub platform: String,
}
impl Hook {
    pub fn payload(&self, reason: &str) -> Value {
        json!({"session_id":self.target.session_id,"platform":self.platform,"reason":reason})
    }
}
impl Opens {
    pub fn open_local(&mut self, target: &SessionRef) -> Gate {
        let queue = self.pending.entry(target.clone()).or_default();

        if queue.len() < 2 {
            queue.push_back(Delivery::default())
        }
        queue.back_mut().expect("delivery").unsettled += 1;
        Gate {
            target: target.clone(),
            token: queue.back().expect("delivery").token.clone(),
        }
    }
    pub fn fire(&mut self, gate: Gate, policy: Option<&Value>, route: &str) {
        let Some(queue) = self.pending.get_mut(&gate.target) else {
            return;
        };
        let Some(delivery) = queue
            .iter_mut()
            .find(|d| std::sync::Arc::ptr_eq(&d.token, &gate.token))
        else {
            return;
        };
        if let Some(p) = policy.filter(|p| p["ignore_user_config"] != true) {
            if let Some(source) = p["source"].as_str() {
                delivery.opened = Some((source.into(), route.into()))
            }
        }
        delivery.unsettled = delivery.unsettled.saturating_sub(1);
    }
    pub fn release(&mut self, gate: Gate) {
        self.fire(gate, None, "")
    }
    pub fn take_ready(&mut self, target: &SessionRef, unused: bool) -> Option<Hook> {
        let queue = self.pending.get_mut(target)?;
        while let Some(d) = queue.front_mut() {
            if d.in_flight || d.unsettled != 0 {
                return None;
            }
            if !unused {
                if let Some((platform, route)) = d.opened.take() {
                    d.in_flight = true;
                    return Some(Hook {
                        target: target.clone(),
                        route,
                        platform,
                    });
                }
            }
            queue.pop_front();
        }
        self.pending.remove(target);
        None
    }
    pub fn complete(&mut self, hook: Hook) {
        if let Some(queue) = self.pending.get_mut(&hook.target) {
            queue.pop_front();
            if queue.is_empty() {
                self.pending.remove(&hook.target);
            }
        }
    }
    pub fn settled(&self, target: &SessionRef, since: Instant, timeout: Duration) -> bool {
        !self.pending.contains_key(target) || since.elapsed() >= timeout.max(Duration::from_secs(5))
    }
}

pub const UNBOUNDED_TURN_WAIT_S: f64 = 5.0;
