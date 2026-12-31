use super::credential_pool_timestamps::singleton_predates_entry;
use serde_json::Value;
/// A refresh result must still be for the selected account and route.
pub fn can_adopt(current: &Value, update: &Value) -> bool {
    ["id", "source", "provider", "base_url"].iter().all(|key| {
        current[*key]
            .as_str()
            .is_some_and(|v| !v.is_empty() && update[*key] == v)
    }) && update["last_status"] != "dead"
        && !singleton_predates_entry(update, current)
}
