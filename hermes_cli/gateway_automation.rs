//! Explicit gateway automation requests. No scheduler, local fallback or automatic evaluation.
use super::gateway_agent::{rpc, Authorized};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Goal,
    Loop,
    Heartbeat,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Goal => "goal",
            Self::Loop => "loop",
            Self::Heartbeat => "heartbeat",
        }
    }

    fn supports(self, op: &str) -> bool {
        matches!(op, "state" | "set" | "pause" | "resume" | "clear")
            || match self {
                Self::Goal => matches!(
                    op,
                    "mark_done"
                        | "add_subgoal"
                        | "remove_subgoal"
                        | "clear_subgoals"
                        | "add_gate"
                        | "remove_gate"
                        | "clear_gates"
                        | "wait_on"
                        | "wait_on_session"
                        | "wait_for_seconds"
                        | "stop_waiting"
                        | "start_blocker_verify"
                        | "abandon_blocker_verify"
                        | "is_waiting"
                        | "command"
                        | "evaluate_after_turn"
                ),
                Self::Loop => matches!(
                    op,
                    "fire_tick" | "abandon_tick" | "complete_tick" | "goal_blocks_tick"
                ),
                Self::Heartbeat => matches!(op, "due_prompt" | "abandon_fire"),
            }
    }
}

pub fn decode(v: Value) -> Value {
    match v {
        Value::Object(mut m) => {
            if m.len() == 1 {
                if let Some(inner) = m.remove("__state__").or_else(|| m.remove("__gate__")) {
                    return inner;
                }
            }
            Value::Object(m.into_iter().map(|(k, v)| (k, decode(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(decode).collect()),
        v => v,
    }
}

pub struct Remote {
    session: String,
    kind: Kind,
    state: Option<Value>,
}

impl Remote {
    pub fn new(session: &str, kind: Kind) -> Self {
        Self {
            session: session.into(),
            kind,
            state: None,
        }
    }

    pub fn state(&self) -> Option<&Value> {
        self.state.as_ref()
    }

    pub fn adopt(&mut self, reply: &Value) -> Result<Value, String> {
        let raw = &reply["state"];
        let state = if let Some(s) = raw.as_str() {
            serde_json::from_str(s).ok()
        } else {
            Some(raw.clone())
        };
        self.state = state.filter(|s| s.is_object() && s["status"] != "cleared");
        let err = &reply["error"];
        if err.is_object() {
            let kind = match err["type"].as_str() {
                Some("ValueError") => "ValueError",
                Some("IndexError") => "IndexError",
                _ => "RuntimeError",
            };
            return Err(format!(
                "{kind}: {}",
                err["message"].as_str().unwrap_or_default()
            ));
        }
        let v = decode(reply["value"].clone());
        if v.is_string() && &v == raw {
            Ok(self.state.clone().unwrap_or(Value::Null))
        } else {
            Ok(v)
        }
    }

    pub fn call(
        &mut self,
        c: &mut impl Authorized,
        op: &str,
        args: &[Value],
        kwargs: Value,
    ) -> Result<Value, String> {
        if self.session.is_empty() || !self.kind.supports(op) || !kwargs.is_object() {
            return Err("invalid automation operation".into());
        }
        let reply = rpc(
            c,
            "session.automation",
            json!({"session_id":self.session,"kind":self.kind.name(),
            "call":op,"args":args,"kwargs":kwargs}),
        )?;
        self.adopt(&reply)
    }

    pub fn refresh(&mut self, c: &mut impl Authorized) -> Result<(), String> {
        self.call(c, "state", &[], json!({})).map(|_| ())
    }

    pub fn is_waiting(&mut self, c: &mut impl Authorized, resuming: bool) -> bool {
        if self.kind != Kind::Goal {
            return false;
        }
        if !resuming
            && !self.state.as_ref().is_some_and(|s| {
                !s["waiting_on_pid"].is_null()
                    || !s["waiting_on_session"].is_null()
                    || s["waiting_until"].as_f64().unwrap_or_default() > 0.
            })
        {
            return false;
        }
        let kwargs = if resuming {
            json!({"resuming":true})
        } else {
            json!({})
        };
        self.call(c, "is_waiting", &[], kwargs)
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    pub fn command(
        &mut self,
        c: &mut impl Authorized,
        arg: &str,
        last: Option<&str>,
    ) -> Result<Value, String> {
        self.call(c, "command", &[json!(arg), json!(last)], json!({}))?
            .as_object()
            .cloned()
            .map(Value::Object)
            .ok_or_else(|| "Goal unavailable: the gateway did not answer.".into())
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        message || "",
        type_field ["type"],
    }
    Reply {
        error,
        state,
        value,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_contract ["contract"],
        set_reset_budget ["reset_budget"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrored_state_precedes_error_and_clearing() {
        let mut m = Remote::new("s", Kind::Goal);
        let r = json!({"state":"{\"status\":\"active\"}","value":[{"__gate__":{"a":1}}]});
        assert_eq!(m.adopt(&r).unwrap()[0]["a"], 1);
        assert!(m.state().is_some());
        assert!(m
            .adopt(&json!({"state":{"status":"cleared"},"error":{"type":"ValueError"}}))
            .is_err());
        assert!(m.state().is_none());
        assert!(!Kind::Heartbeat.supports("command"));
    }
}
