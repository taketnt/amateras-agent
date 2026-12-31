//! The legacy handlers never take over mutations owned by the shared runtime.
use crate::gateway::{runtime_bootstrap, session_controls::AuthorityConnection};
pub fn interactive(actor: &AuthorityConnection) -> bool {
    runtime_bootstrap::capabilities("interactive")
        .is_some_and(|set| set.iter().all(|cap| actor.allows(cap)))
}
pub fn legacy_fallback_allowed(actor: &AuthorityConnection, method: &str) -> bool {
    if !interactive(actor)
        || actor.draining
        || matches!(
            method,
            "process.stop" | "delegation.pause" | "reload.mcp" | "reload.env" | "agents.list"
        )
    {
        return false;
    }
    !["session.", "prompt.", "message."]
        .iter()
        .any(|prefix| method.starts_with(prefix))
        || matches!(
            method,
            "session.most_recent"
                | "session.active_list"
                | "session.events.stats"
                | "session.foreign.list"
                | "session.foreign.preview"
                | "session.foreign.import"
        )
}
