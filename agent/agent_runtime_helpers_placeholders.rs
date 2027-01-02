use serde_json::{json, Value};
pub const INTERRUPTED_PLACEHOLDER: &str = "[interrupt: no assistant output for this turn]";
pub const LEGACY_INTERRUPTED_PLACEHOLDER: &str = "[response interrupted]";
pub fn hidden_interrupt_placeholder_row() -> Value {
    json!({"role":"assistant","content":"","display_kind":"hidden","api_content":INTERRUPTED_PLACEHOLDER})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_row_carries_the_placeholder_as_api_content() {
        let row = hidden_interrupt_placeholder_row();
        assert_eq!(
            row,
            json!({"role": "assistant", "content": "", "display_kind": "hidden", "api_content": "[interrupt: no assistant output for this turn]"})
        );
        assert_ne!(INTERRUPTED_PLACEHOLDER, LEGACY_INTERRUPTED_PLACEHOLDER);
        assert_eq!(LEGACY_INTERRUPTED_PLACEHOLDER, "[response interrupted]");
    }
}
