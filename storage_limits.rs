//! Resume and export limits are independent. Zero means unlimited.
use serde_json::Value;
pub const MAX_SAFE_MESSAGES: usize = 20_000;
fn configured_transcript_limit(config: &Value, key: &str) -> usize {
    let v = &config["sessions"][key];
    v.as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| v.as_str()?.trim().parse().ok())
        .unwrap_or(MAX_SAFE_MESSAGES)
}
pub fn resolved_max_resume_messages(config: &Value) -> usize {
    configured_transcript_limit(config, "max_resume_messages")
}
pub fn resolved_max_export_messages(config: &Value) -> usize {
    configured_transcript_limit(config, "max_export_messages")
}
