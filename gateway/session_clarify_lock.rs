use super::session_server_requests::{ServerRequests, Viewer};
use serde_json::{json, Value};
pub fn clarify_lock(
    requests: &mut ServerRequests,
    viewer: &Viewer<'_>,
    params: &Value,
) -> Result<Value, &'static str> {
    let id = |k: &str| {
        params[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid_params")
    };
    let answer = match params.get("answer") {
        None => json!(""),
        Some(v @ (Value::Null | Value::String(_))) => v.clone(),
        Some(v) => json!(v.to_string()),
    };
    if answer.as_str().is_some_and(|s| s.chars().count() > 16384) {
        return Err("invalid_params");
    }
    Ok(
        match requests.lock_answer(viewer, id("request_id")?, id("question_id")?, answer)? {
            None => json!({"status":"expired"}),
            Some(remaining) => json!({"status":"ok","remaining":remaining}),
        },
    )
}

crate::native::inputs::fields! {
    Params {
        answer => "",
        question_id,
        request_id,
    }
}
