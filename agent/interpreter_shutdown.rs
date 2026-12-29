//! Explicit finalization state, also accepting shutdown messages from foreign executors.
pub fn interpreter_shutting_down(finalizing: bool, error: Option<&str>) -> bool {
    finalizing
        || error.is_some_and(|e| {
            e.to_ascii_lowercase()
                .contains("cannot schedule new futures")
        })
}
#[test]
fn shutdown_race() {
    assert!(interpreter_shutting_down(
        false,
        Some("Cannot schedule new futures after shutdown")
    ));
    assert!(interpreter_shutting_down(true, None));
    assert!(!interpreter_shutting_down(false, Some("connection closed")));
}
