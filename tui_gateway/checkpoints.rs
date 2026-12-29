//! Checkpoint enablement for agents created by the terminal gateway: an explicit
//! environment opt-in wins, otherwise the `checkpoints` configuration applies.

use crate::agent::checkpoints::refs::resolve_checkpoint_ref;
use crate::utils::env::is_truthy_value;
use serde_json::Value;

pub const CHECKPOINTS_ENV: &str = "AMATERAS_TUI_CHECKPOINTS";

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Accepts the legacy `checkpoints: true` form. Checkpoints are off by default.
pub fn load_checkpoints_enabled(config: &Value) -> bool {
    match config.get("checkpoints") {
        Some(Value::Bool(enabled)) => *enabled,
        Some(Value::Object(section)) => section.get("enabled").is_some_and(truthy),
        _ => false,
    }
}

/// `env` is the value of [`CHECKPOINTS_ENV`], if set.
pub fn resolve_checkpoints_enabled(env: Option<&str>, config: &Value) -> bool {
    match env {
        Some(value) => is_truthy_value(&value.into(), false),
        None => load_checkpoints_enabled(config),
    }
}

/// A `/rollback` number or hash to the checkpoint's hash.
pub fn resolve_checkpoint_hash(checkpoints: &[Value], reference: &str) -> Result<String, String> {
    resolve_checkpoint_ref(checkpoints, reference)
}
