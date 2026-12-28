pub use crate::persistence::core::keys::profile_from_session_key_namespace;
/// Gateway accepts short keys and treats an empty namespace as default.
pub fn profile_from_session_key(key: &str) -> Option<&str> {
    let ns = key.strip_prefix("agent:")?.split(':').next()?;
    Some(if ns.is_empty() {
        "default"
    } else {
        profile_from_session_key_namespace(ns)
    })
}
