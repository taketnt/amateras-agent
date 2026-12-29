//! Shared board constants. SQL ordering can only be selected by a known key.
pub use super::kanban_workflow::DEFAULT_STATUSES as VALID_STATUSES;
pub const VALID_INITIAL_STATUSES: &[&str] = &["running", "blocked"];
pub const VALID_BLOCK_KINDS: &[&str] = &["dependency", "needs_input", "capability", "transient"];
pub const DEFAULT_CLAIM_TTL_SECONDS: i64 = 15 * 60;
pub const DEFAULT_FAILURE_LIMIT: i64 = 2;
pub const NOTIFY_DELIVERY_MODES: &[&str] = &["notify", "notify+wake", "wake"];
pub const VALID_SORT_ORDERS: &[(&str, &str)] = &[
    ("created", "created_at ASC, id ASC"),
    ("created-desc", "created_at DESC, id DESC"),
    ("priority", "priority DESC, created_at ASC"),
    ("priority-desc", "priority ASC, created_at ASC"),
    ("status", "status ASC, created_at ASC"),
    ("assignee", "assignee ASC, created_at ASC"),
    ("title", "title ASC, id ASC"),
    ("updated", "started_at DESC NULLS LAST, created_at DESC"),
    ("completed-desc", "completed_at DESC NULLS LAST, id DESC"),
];
pub fn sort_order(key: &str) -> Option<&'static str> {
    VALID_SORT_ORDERS
        .iter()
        .find_map(|(k, v)| (*k == key).then_some(*v))
}
