//! Publish through a scoped gateway binding first. A delegated session must
//! never overwrite the parent process's fallback session id.
pub fn publish_session_id(
    session_id: &str,
    delegated_child: bool,
    set_current: impl FnOnce(&str) -> bool,
    set_fallback: impl FnOnce(&str, &str),
) {
    if !set_current(session_id) && !delegated_child {
        set_fallback("AMATERAS_SESSION_ID", session_id);
    }
}

pub fn writer_interface<T>(
    persistence: Option<&mut T>,
    store_present: bool,
    read_only: bool,
) -> Option<&mut T> {
    persistence.filter(|_| store_present && !read_only)
}

pub fn stand_in_interface<T>(store: Option<&mut T>, read_only: bool) -> Option<&mut T> {
    writer_interface(store, true, read_only)
}
pub use writer_interface as agent_interface;
