use super::{
    interrupt_control::InterruptControl,
    repetition_guard::{is_runaway_repetition, REPETITION_LOOP_INTERRUPTED},
    turn_api_request::validate_payload,
    turn_response_check::assistant_choice,
    turn_retry_state::TurnRetryState,
};
use serde_json::{json, Value};

pub fn should_stream(options: &Value) -> bool {
    let base = options["base_url"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let streaming = options["profile"]["supports_streaming"].as_bool();
    options["_disable_streaming"] != true
        && !base.starts_with("acp://")
        && !base.starts_with("acp+tcp://")
        && streaming != Some(false)
        && (options["external_process"] != true || streaming == Some(true))
        && (options["provider"] != "moa" || options["has_stream_consumers"] == true)
}

pub fn perform_api_call(
    request: &Value,
    send: impl FnOnce(&Value) -> Result<Value, String>,
) -> Result<Value, String> {
    validate_payload(request)?;
    assistant_choice(send(request)?)
}

#[derive(Debug)]
pub enum ApiCallVerdict {
    Accepted(Value),
    Redirected { usage: Value },
    Interrupted { usage: Value },
}

struct InFlight<'a>(&'a InterruptControl);
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.set_active(false, false);
    }
}

pub fn perform_controlled_api_call(
    request: &Value,
    rows: &mut [Value],
    control: &InterruptControl,
    retry: &mut TurnRetryState,
    send: impl FnOnce(&Value) -> Result<Value, String>,
) -> Result<ApiCallVerdict, String> {
    validate_payload(request)?;
    control.set_active(true, false);
    let inflight = InFlight(control);
    let result = if control.has_pending_redirect() || control.is_interrupt_requested() {
        None
    } else {
        control.note_model_dispatch(rows);
        Some(send(request)?)
    };
    drop(inflight);
    if result.is_some() {
        control.note_model_response();
    }
    let usage = result
        .as_ref()
        .map(|v| v["usage"].clone())
        .unwrap_or_default();
    if control.has_pending_redirect() {
        if control.clear_interrupt(true, false) {
            retry.restart_with_redirected_messages = true;
            return Ok(ApiCallVerdict::Redirected { usage });
        }
        return Ok(ApiCallVerdict::Interrupted { usage });
    }
    if control.is_interrupt_requested() {
        return Ok(ApiCallVerdict::Interrupted { usage });
    }
    match result {
        None => Ok(ApiCallVerdict::Interrupted { usage }),
        Some(response) => assistant_choice(response).map(ApiCallVerdict::Accepted),
    }
}

pub fn handle_api_interrupt(
    rows: &mut Vec<Value>,
    partial: &str,
    elapsed: f64,
    persist: impl FnOnce(&[Value]),
) -> String {
    let mut text = String::new();
    let mut rest = partial;
    while let Some((visible, thought)) = rest.split_once("<think>") {
        text.push_str(visible);
        rest = thought
            .split_once("</think>")
            .map(|(_, tail)| tail)
            .unwrap_or_default();
    }
    text.push_str(rest);
    let text = text.trim();
    let answer = if text.is_empty() {
        format!("Interrupted while waiting for the model ({elapsed:.1}s elapsed).")
    } else if is_runaway_repetition(text) {
        rows.push(json!({"role":"assistant","content":"","finish_reason":"interrupted","display_metadata":{"hidden":true,"interrupted":true}}));
        REPETITION_LOOP_INTERRUPTED.to_owned()
    } else {
        rows.push(json!({"role":"assistant","content":text,"finish_reason":"interrupted","display_metadata":{"interrupted":true}}));
        text.to_owned()
    };
    persist(rows);
    answer
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ApiInterruptVerdict {
        action: String,
        thinking_spinner: serde_json::Value,
        interrupted: serde_json::Value,
        final_response: serde_json::Value,
    }
}
