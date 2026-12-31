use serde_json::Value;
pub fn absolute(v: &Value) -> Option<f64> {
    super::provider_error_resets::absolute(v).filter(|n| *n > 0.)
}
pub fn singleton_predates_entry(state: &Value, entry: &Value) -> bool {
    matches!((absolute(&state["last_refresh"]),absolute(&entry["last_refresh"])),(Some(a),Some(b)) if a<b)
}
