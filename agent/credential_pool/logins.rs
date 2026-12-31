use super::entries::Entry;
use serde_json::{json, Value};
pub fn view(entry: &Entry, current: Option<&str>, now: f64) -> Option<Value> {
    let kind = entry.source.strip_prefix("manual:")?;
    let state = if entry.dead {
        "signed_out"
    } else if entry.exhausted && entry.reset.is_some_and(|t| t > now) {
        "rate_limited"
    } else if Some(entry.id.as_str()) == current {
        "active"
    } else {
        "ready"
    };
    Some(
        json!({"id":entry.id,"label":entry.label,"kind":kind,"state":state,"reset_at":if state=="rate_limited"{entry.reset}else{None}}),
    )
}
