//! Classic CLI gateway state. The authorized host owns all I/O and event delivery.
use super::gateway_side::SIDE_EVENTS;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};

pub const RESUME_REFUSALS: [&str; 2] = ["not_found", "permission_denied"];
pub const RESUME_GONE: [&str; 3] = ["not_found", "permission_denied", "profile_mismatch"];
const REMEMBERED_ROWS: usize = 256;

pub fn lost_before(lost: Option<u64>, epoch: Option<u64>) -> bool {
    lost.zip(epoch).is_some_and(|(a, b)| a < b)
}

pub fn usage_warm_until(usage: &Value) -> (bool, Option<f64>) {
    let speaks = [
        "api_calls",
        "calls",
        "prompt_cache_warm_until",
        "cache_warm_until",
    ]
    .iter()
    .any(|k| usage.get(*k).is_some());
    let until = usage
        .get("prompt_cache_warm_until")
        .unwrap_or(&usage["cache_warm_until"]);
    (speaks, until.as_f64())
}

#[derive(Default)]
pub struct SessionState {
    pub session_id: String,
    pub info: Value,
    pub title: Option<String>,
    pub todo_state: Option<Value>,
    pub revision: Value,
    pub subscription_id: Value,
    pub execution_generation: Value,
    pub messages: Vec<Value>,
    pub usage: Value,
    pub cache_warm_until: Option<f64>,
    pub pending: Vec<Value>,
    pub pending_seq: u64,
    pub gaps: u64,
    pub attached_gaps: u64,
    pub own_inputs: VecDeque<String>,
    pub admission_rows: VecDeque<Value>,
}

impl SessionState {
    fn remember_pending(&mut self, v: &Value) {
        let Some(rows) = v["pending"].as_array() else {
            return;
        };
        self.pending.clone_from(rows);
        self.pending_seq += 1;
        for row in rows {
            let Some(id) = row["admission_id"].as_str() else {
                continue;
            };
            if let Some(old) = self
                .admission_rows
                .iter_mut()
                .find(|r| r["admission_id"] == id)
            {
                *old = row.clone();
            } else {
                self.admission_rows.push_back(row.clone());
                if self.admission_rows.len() > REMEMBERED_ROWS {
                    self.admission_rows.pop_front();
                }
            }
        }
    }

    fn update_title(&mut self) {
        if let Some(title) = self.info["title"].as_str().filter(|s| !s.is_empty()) {
            self.title = Some(title.to_owned());
        }
    }

    pub fn adopt_snapshot(&mut self, snapshot: &Value) {
        self.info = snapshot
            .get("info")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let (true, end) = usage_warm_until(&self.info["usage"]) {
            self.cache_warm_until = end;
        }
        for (field, slot) in [
            ("revision", &mut self.revision),
            ("subscription_id", &mut self.subscription_id),
            ("execution_generation", &mut self.execution_generation),
        ] {
            if let Some(v) = snapshot.get(field) {
                *slot = v.clone();
            }
        }
        self.messages = snapshot["messages"].as_array().cloned().unwrap_or_default();
        if let Some(todo) = snapshot.get("todo_state") {
            self.todo_state = todo.is_object().then(|| todo.clone());
        }
        self.remember_pending(snapshot);
        self.update_title();
        self.attached_gaps = self.gaps;
    }

    pub fn mark_own(&mut self, id: &str) {
        if self.own_inputs.iter().any(|s| s == id) {
            return;
        }
        self.own_inputs.push_back(id.to_owned());
        if self.own_inputs.len() > REMEMBERED_ROWS {
            self.own_inputs.pop_front();
        }
    }

    pub fn runs_route(&self, model: &str, provider: &str) -> bool {
        let current = self.info["provider"].as_str().unwrap_or_default();
        !model.is_empty()
            && self.info["model"] == model
            && (provider.is_empty() || current.is_empty() || current == provider)
    }

    pub fn apply_usage(&mut self, usage: &Value) {
        if usage.is_object() {
            self.usage = usage.clone();
            if let (true, end) = usage_warm_until(usage) {
                self.cache_warm_until = end;
            }
        }
    }

    pub fn apply_event(&mut self, kind: &str, payload: &Value) {
        match kind {
            "session.info" | "session.updated" if payload.is_object() => {
                for (k, v) in payload.as_object().into_iter().flatten() {
                    if k != "session_id" {
                        self.info[k.as_str()] = v.clone();
                    }
                }
                self.remember_pending(payload);
                self.update_title();
            }
            "todo.updated" if payload.is_object() => {
                let todos = payload["todos"].as_array().cloned().unwrap_or_default();
                self.todo_state = Some(json!({"todos":todos,"revision":payload["revision"]}));
            }
            "session.usage" => {
                if payload["api_calls"].is_number() || !payload["usage"].is_object() {
                    self.apply_usage(payload);
                } else {
                    self.apply_usage(&payload["usage"]);
                }
            }
            "session.replay_gap" => self.gaps += 1,
            _ => {}
        }
    }
}

#[derive(Default)]
pub struct GatewayConnection {
    epoch: u64,
    live: bool,
    closed: bool,
    declared: Option<u64>,
    pub states: BTreeMap<String, SessionState>,
    pub skills_rev: u64,
    pub side: BTreeMap<String, VecDeque<Value>>,
    pub owned: BTreeMap<String, VecDeque<Value>>,
}

impl GatewayConnection {
    pub fn state(&mut self, session: &str) -> &mut SessionState {
        self.states
            .entry(session.to_owned())
            .or_insert_with(|| SessionState {
                session_id: session.into(),
                info: json!({}),
                ..Default::default()
            })
    }

    /// Bind one explicitly opened and authenticated socket generation.
    pub fn attach(&mut self) -> Option<u64> {
        if self.closed || self.live {
            return None;
        }
        self.epoch = self.epoch.checked_add(1)?;
        self.live = true;
        Some(self.epoch)
    }

    pub fn disconnect(&mut self, epoch: u64) {
        if self.epoch == epoch {
            self.live = false;
            self.declared = None;
            self.owned.clear();
            self.side.clear();
        }
    }

    pub fn close(&mut self) {
        self.disconnect(self.epoch);
        self.closed = true;
    }

    pub fn declare_attachments(&mut self, epoch: u64, describe_ok_or_legacy: bool) {
        if self.live && self.epoch == epoch {
            self.declared = describe_ok_or_legacy.then_some(epoch);
        }
    }

    pub fn check_call(&self, epoch: u64, method: &str) -> Result<(), &'static str> {
        if !self.live || epoch != self.epoch {
            return Err("not sent");
        }
        if matches!(method, "image.attach_bytes" | "media.attach_bytes")
            && self.declared != Some(epoch)
        {
            return Err("runtime.describe required on this connection");
        }
        Ok(())
    }

    /// True means the host should forward the event to the foreground viewer.
    pub fn route_event(&mut self, epoch: u64, frame: &Value) -> bool {
        if !self.live || epoch != self.epoch {
            return false;
        }
        let p = &frame["params"];
        if frame.get("method").is_some() && frame.get("id").is_some() {
            if let Some(queue) = p["owner"].as_str().and_then(|o| self.owned.get_mut(o)) {
                queue.push_back(frame.clone());
                return false;
            }
        }
        let kind = p["type"].as_str().unwrap_or_default();
        let payload = &p["payload"];
        if SIDE_EVENTS.contains(&kind) {
            if let Some(id) = payload["task_id"].as_str().filter(|id| !id.is_empty()) {
                self.side
                    .entry(id.into())
                    .or_default()
                    .push_back(payload.clone());
                return false;
            }
        }
        if kind == "skills.changed" {
            self.skills_rev += 1;
        }
        if let Some(state) = p["session_id"]
            .as_str()
            .and_then(|id| self.states.get_mut(id))
        {
            state.apply_event(kind, payload);
        }
        true
    }
}

impl GatewayConnection {
    pub fn connect(
        &mut self,
        client: &mut super::gateway_client::GatewayClient<super::gateway_client::Socket>,
    ) -> Result<(u64, crate::contracts::canonical::RuntimeDescribe), super::gateway_client::Failure>
    {
        let info = client.negotiate()?;
        let epoch = self
            .attach()
            .ok_or(super::gateway_client::Failure::NotSent)?;
        self.declare_attachments(epoch, true);
        Ok((epoch, info))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_null_clears_plan_and_usage_delta_keeps_cache() {
        let mut state = SessionState::default();
        state.adopt_snapshot(
            &json!({"info":{"usage":{"cache_warm_until":25}},"todo_state":{"todos":[]}}),
        );
        state.adopt_snapshot(&json!({"info":{}}));
        assert!(state.todo_state.is_some());
        state.apply_usage(&json!({"tokens":1}));
        assert_eq!(state.cache_warm_until, Some(25.0));
        state.apply_event("session.usage", &json!({"usage":{"api_calls":1}}));
        assert_eq!(state.cache_warm_until, None);
        state.adopt_snapshot(&json!({"todo_state":null}));
        assert!(state.todo_state.is_none());
    }

    #[test]
    fn old_epoch_cannot_upload_or_route() {
        let mut conn = GatewayConnection::default();
        let first = conn.attach().unwrap();
        conn.declare_attachments(first, true);
        assert!(conn.check_call(first, "image.attach_bytes").is_ok());
        conn.disconnect(first);
        let second = conn.attach().unwrap();
        assert!(!conn.route_event(first, &json!({})));
        assert!(conn.check_call(second, "image.attach_bytes").is_err());
        conn.close();
        assert!(conn.attach().is_none());
    }
}
