//! Wire fields for the text input and status subset of /v1/runs.
//! The HTTP adapter owns authorization, durable admission and execution.
use serde_json::{json, Value};

pub fn run_user_message(input: &Value) -> Result<&str, &'static str> {
    let message = match input {
        Value::String(s) => Some(s.as_str()),
        Value::Array(items) => items.last().and_then(|v| v.get("content")?.as_str()),
        _ => None,
    };
    message
        .filter(|s| !s.is_empty())
        .ok_or("expected nonempty text input")
}

/// Return the JSON body and the optional Idempotency-Replayed header for HTTP 202.
pub fn accepted_response(
    run_id: &str,
    status: &str,
    replayed: bool,
) -> (Value, Option<(&'static str, &'static str)>) {
    (
        json!({"run_id":run_id,"status":status,"replayed":replayed}),
        replayed.then_some(("Idempotency-Replayed", "true")),
    )
}

pub fn terminal_run_status(result: &Value) -> Value {
    let interrupted = result["interrupted"] == true;
    let partial = result["partial"] == true;
    let completed =
        !interrupted && result["failed"] != true && !partial && result["completed"] != false;
    let status = if interrupted {
        "cancelled"
    } else if completed {
        "completed"
    } else {
        "failed"
    };
    let mut fields =
        json!({"status":status,"completed":completed,"partial":partial,"interrupted":interrupted});
    if completed {
        fields["output"] = json!(result["final_response"].as_str().unwrap_or(""));
    } else if let Some(reason) = result["turn_exit_reason"]
        .as_str()
        .filter(|v| !v.is_empty())
    {
        fields["turn_exit_reason"] = json!(reason);
    }
    fields
}

use crate::{native::stdio::Stdio, Agent};
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub(super) struct Run {
    request: Value,
    state: Mutex<Value>,
    finished: Condvar,
}
impl Run {
    pub fn snapshot(&self) -> Value {
        self.state.lock().unwrap().clone()
    }

    pub fn terminal_event(&self) -> Option<Value> {
        let (state, _) = self
            .finished
            .wait_timeout_while(self.state.lock().unwrap(), Duration::from_secs(10), |s| {
                s["status"] == "running"
            })
            .unwrap();
        if state["status"] == "running" {
            return None;
        }
        let mut event = json!({"seq":0,"event":format!("run.{}",state["status"].as_str().unwrap()),
            "timestamp":state["updated_at"],"run_id":state["run_id"]});
        for key in ["output", "completed", "partial", "interrupted", "error"] {
            if let Some(v) = state.get(key) {
                event[key] = v.clone();
            }
        }
        Some(event)
    }

    fn execute(&self) {
        let mut agent = Agent::default();
        let result = agent.turn(self.request["input"].as_str().unwrap(), &mut Stdio, 12);
        let mut fields = match result {
            Ok(answer) => terminal_run_status(&json!({"final_response":answer})),
            Err(e) if e == "turn interrupted" => terminal_run_status(&json!({"interrupted":true})),
            Err(e) => {
                let mut failure = terminal_run_status(
                    &json!({"failed":true,"partial":e=="step budget exhausted"}),
                );
                failure["error"] = json!("Agent turn failed");
                failure
            }
        };
        fields["updated_at"] = json!(now());
        let mut state = self.state.lock().unwrap();
        state
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        self.finished.notify_all();
    }
}

#[derive(Default)]
pub(super) struct Runs {
    pub by_id: HashMap<String, Arc<Run>>,
    keys: HashMap<String, String>,
}
pub(super) type Failure = (u16, &'static str);
impl Runs {
    pub fn admit(&mut self, body: Value, key: Option<String>) -> Result<(Value, bool), Failure> {
        // Refuse unimplemented session/model options instead of silently dropping them.
        if body.as_object().map(|o| o.len()) != Some(1)
            || !body["input"].is_string()
            || run_user_message(&body["input"]).is_err()
        {
            return Err((400, "invalid_request"));
        }
        if let Some(k) = &key {
            if k.is_empty() || k.len() > 255 || !k.bytes().all(|b| b.is_ascii_graphic()) {
                return Err((400, "invalid_idempotency_key"));
            }
            if let Some(id) = self.keys.get(k) {
                let run = &self.by_id[id];
                if run.request != body {
                    return Err((409, "idempotency_key_conflict"));
                }
                let snapshot = run.snapshot();
                return Ok((
                    accepted_response(id, snapshot["status"].as_str().unwrap(), true).0,
                    true,
                ));
            }
        }
        // One provider stream, one turn at a time. Never evict a key and replay a tool.
        if self.by_id.len() >= 128 {
            return Err((503, "run_capacity"));
        }
        if self
            .by_id
            .values()
            .any(|r| r.state.lock().unwrap()["status"] == "running")
        {
            return Err((429, "run_busy"));
        }
        let timestamp = now();
        let id = format!("run_{:016x}{:016x}", timestamp.to_bits(), self.by_id.len());
        let run = Arc::new(Run {
            request: body,
            state: Mutex::new(
                json!({"run_id":id,"object":"hermes.run","status":"running","created_at":timestamp,"updated_at":timestamp}),
            ),
            finished: Condvar::new(),
        });
        let worker = run.clone();
        std::thread::Builder::new()
            .spawn(move || worker.execute())
            .map_err(|_| (503, "worker_unavailable"))?;
        self.by_id.insert(id.clone(), run);
        if let Some(k) = key {
            self.keys.insert(k, id.clone());
        }
        Ok((accepted_response(&id, "started", false).0, false))
    }
}
