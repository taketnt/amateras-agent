use serde_json::Value;

pub fn is_machinery(row: &Value) -> bool {
    matches!(
        row["display_kind"].as_str(),
        Some("internal_notification" | "process_complete" | "async_delegation_complete")
    )
}
