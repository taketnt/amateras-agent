use serde_json::Value;

/// Reject the entire update before changing state, including on replacement.
pub(super) fn prepare(input: &[Value], merge: bool) -> Result<Vec<&Value>, &'static str> {
    if input.iter().any(|item| !item.is_object()) {
        return Err("expected todo object");
    }
    super::prepare_original(input, merge)
}
