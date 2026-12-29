//! Automatic gateway notices must not trigger another bot's inbound turn.
use serde_json::Value;
pub fn automatic_notices_allowed(source: &Value) -> bool {
    source["is_bot"].as_bool() != Some(true)
}
