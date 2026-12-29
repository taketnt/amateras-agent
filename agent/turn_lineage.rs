//! A presence marker, including an explicitly empty value.
use std::collections::HashMap;
pub const TURN_LINEAGE_ENV: &str = "AMATERAS_TURN_LINEAGE";
pub const LINEAGE_MARKERS: [&str; 3] = [
    TURN_LINEAGE_ENV,
    "AMATERAS_DELEGATED_CHILD_CONTEXT",
    "AMATERAS_KANBAN_TASK",
];
pub fn mark_turn_child_env(env: &mut HashMap<String, String>) -> &mut HashMap<String, String> {
    env.insert(TURN_LINEAGE_ENV.into(), "1".into());
    env
}
pub fn carries_marker(env: &HashMap<String, String>) -> bool {
    LINEAGE_MARKERS.iter().any(|&k| env.contains_key(k))
}
pub fn launched_by_amateras_turn() -> bool {
    LINEAGE_MARKERS
        .iter()
        .any(|k| std::env::var_os(k).is_some())
}
