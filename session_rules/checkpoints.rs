//! Checkpoint selection operates on sidecars without decrypting or validating their issuer.
use serde_json::Value;

pub fn is_compaction_item(item: &Value) -> bool {
    item["type"] == "compaction"
}
pub fn is_usable_checkpoint(item: &Value) -> bool {
    is_compaction_item(item)
        && item["encrypted_content"].as_str().is_some_and(|s| {
            !s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}'))
                .is_empty()
        })
}
pub fn has_compaction_checkpoint(items: &Value) -> bool {
    items
        .as_array()
        .is_some_and(|a| a.iter().any(is_usable_checkpoint))
}
/// None leaves the sidecar untouched. Some(empty) retires it entirely.
pub fn without_checkpoints(items: &Value) -> Option<Vec<Value>> {
    let rows = items.as_array()?;
    rows.iter().any(is_compaction_item).then(|| {
        rows.iter()
            .filter(|r| !is_compaction_item(r))
            .cloned()
            .collect()
    })
}
/// None represents the upstream -1 sentinel.
pub fn newest_checkpoint_carrier(messages: &[Value], key: &str) -> Option<usize> {
    messages
        .iter()
        .rposition(|msg| msg["role"] == "assistant" && has_compaction_checkpoint(&msg[key]))
}
