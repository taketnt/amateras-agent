//! All enabled transports preserve their own thread key. Profile binding still
//! selects the correct persistence handle when a shared gateway multiplexes users.
use super::session_identity::RoutingIdentity;
use std::path::Path;
pub fn dm_thread_key_source<T>(source: &T) -> &T {
    source
}
pub fn dm_thread_batch_suffix() -> &'static str {
    ""
}
pub fn session_db_for_source<T, E>(
    pinned: bool,
    identity: Option<&RoutingIdentity>,
    open_for: impl FnOnce(&Path) -> Result<T, E>,
    scoped: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    if let Some(id) = identity.filter(|id| id.multiplexed && !pinned) {
        return open_for(&id.runtime_home);
    }
    scoped()
}

crate::native::inputs::fields! {
    Extra {
        dm_topics,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        chat_id,
        topics,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Topic {
        thread_id || "",
    }
}
