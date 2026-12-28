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
