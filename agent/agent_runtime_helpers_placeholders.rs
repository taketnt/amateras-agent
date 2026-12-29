use serde_json::{json, Value};
pub const INTERRUPTED_PLACEHOLDER: &str = "[interrupt: no assistant output for this turn]";
pub const LEGACY_INTERRUPTED_PLACEHOLDER: &str = "[response interrupted]";
pub fn hidden_interrupt_placeholder_row() -> Value {
    json!({"role":"assistant","content":"","display_kind":"hidden","api_content":INTERRUPTED_PLACEHOLDER})
}
