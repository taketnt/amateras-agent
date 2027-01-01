//! Post-admission consumer, scoped to the verified source profile.
use serde_json::{json, Value};
pub const POST_ADMISSION_HOOK: &str = "post_gateway_admission";
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsumerResult {
    Continue,
    Handled(Option<String>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookError {
    Cancelled,
    Unavailable,
    ProfileRejected,
}
pub fn consume_results(results: &[Value]) -> ConsumerResult {
    for v in results {
        if v["action"] == "handled" {
            return ConsumerResult::Handled(
                v["reply"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned),
            );
        }
    }
    ConsumerResult::Continue
}
/// The caller supplies a registered local hook, never an automatically loaded plugin.
pub fn run_post_admission_hook(
    event: &Value,
    key: &str,
    multiplex: bool,
    routed_profile: Option<&str>,
    invoke: impl FnOnce(Option<&str>, &str, &Value) -> Result<Vec<Value>, HookError>,
) -> Result<ConsumerResult, HookError> {
    let profile = if multiplex {
        Some(
            routed_profile
                .filter(|v| !v.trim().is_empty())
                .ok_or(HookError::ProfileRejected)?,
        )
    } else {
        None
    };
    let source = &event["source"];
    let mut clean = json!({});
    for field in [
        "platform",
        "chat_id",
        "thread_id",
        "user_id",
        "chat_type",
        "user_name",
        "profile",
        "is_bot",
    ] {
        if let Some(value) = source
            .get(field)
            .filter(|v| v.is_string() || v.is_number() || v.is_boolean())
        {
            clean[field] = value.clone()
        }
    }
    let payload = json!({"session_key":key,"platform":source["platform"].as_str().unwrap_or(""),"source":clean,
        "message_id":event["message_id"],"text":event["text"].as_str().unwrap_or("")});
    match invoke(profile, POST_ADMISSION_HOOK, &payload) {
        Ok(results) => Ok(consume_results(&results)),
        Err(HookError::Unavailable) => Ok(ConsumerResult::Continue),
        Err(error) => Err(error),
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        action,
        reply,
    }
}

crate::native::inputs::checks! {
    Result {
        action_is_handled ["action"] eq => "handled",
    }
}
