pub fn profile_from_session_key_namespace(namespace: &str) -> &str {
    match namespace {
        "main" => "default",
        "main~" => "main",
        other => other,
    }
}
/// Storage requires a nonempty namespace and a following separator.
pub fn session_key_profile(key: &str) -> Option<&str> {
    let (ns, _) = key.strip_prefix("agent:")?.split_once(':')?;
    (!ns.is_empty()).then(|| profile_from_session_key_namespace(ns))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_namespaces_disambiguate_main() {
        assert_eq!(session_key_profile("agent:main:slack"), Some("default"));
        assert_eq!(session_key_profile("agent:main~:slack"), Some("main"));
        assert_eq!(session_key_profile("agent:仕事:"), Some("仕事"));
        for raw in ["", "agent::chat", "agent:main", "room:main:chat"] {
            assert_eq!(session_key_profile(raw), None);
        }
    }
}
