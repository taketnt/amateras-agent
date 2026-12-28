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
