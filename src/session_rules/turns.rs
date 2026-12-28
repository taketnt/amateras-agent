use serde_json::Value;

pub const TOOL_CALL_UID: &str = "_tool_call_uid";
pub const TOOL_CALL_UIDS: &str = "_tool_call_uids";

/// Responses uses call_id, while Chat Completions uses id.
pub fn coalesce_tool_call_id(call: &Value) -> &str {
    for field in ["call_id", "id"] {
        if let Some(raw) = call[field]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some((left, _)) = raw.split_once('|') {
                if !left.trim().is_empty() {
                    return left.trim();
                }
            }
            return raw;
        }
    }
    ""
}
