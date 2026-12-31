//! Public summary never includes the free-form preview. No upload or disk access.
use super::debug_summary::{config_shape, log_counts};
use serde_json::{json, Value};
pub fn summary(log: &str, config: &Value, defaults: &Value) -> Value {
    json!({"logs":log_counts(log,&["agent","gateway","tools","api"]),"config":config_shape(config,defaults)})
}
