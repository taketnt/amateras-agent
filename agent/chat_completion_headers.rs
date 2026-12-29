//! Standard non-streaming path only. No usage-window or billing hooks.
use serde_json::Value;
pub fn chat_completion_capturing_headers<E>(
    api_kwargs: &Value,
    create: impl FnOnce(&Value) -> Result<Value, E>,
) -> Result<Value, E> {
    create(api_kwargs)
}
