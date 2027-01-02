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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_slot_of_an_agent_key() {
        assert_eq!(profile_from_session_key(""), None);
        assert_eq!(profile_from_session_key("agent"), None);
        assert_eq!(profile_from_session_key("other:main:x"), None);
        assert_eq!(profile_from_session_key("agent::x"), Some("default"));
        assert_eq!(profile_from_session_key("agent:main:x"), Some("default"));
        assert_eq!(profile_from_session_key("agent:main~:x"), Some("main"));
        assert_eq!(profile_from_session_key("agent:work"), Some("work"));
    }
}
