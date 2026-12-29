//! Update only the runtime whose current key is still the one being rotated.
pub fn rotate_runtime_main_api_key(runtime: &mut serde_json::Value, old: &str, new: &str) -> bool {
    if runtime.get("api_key").and_then(serde_json::Value::as_str) != Some(old) {
        return false;
    }
    runtime["api_key"] = new.trim().into();
    true
}
