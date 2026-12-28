fn decode(namespace: &str) -> &str {
    match namespace {
        "main" => "default",
        "main~" => "main",
        other => other,
    }
}
/// Gateway accepts short keys and treats an empty namespace as default.
pub fn profile_from_session_key(key: &str) -> Option<&str> {
    let ns = key.strip_prefix("agent:")?.split(':').next()?;
    Some(if ns.is_empty() { "default" } else { decode(ns) })
}
/// Storage requires a nonempty namespace and a following separator.
pub fn session_key_profile(key: &str) -> Option<&str> {
    let (ns, _) = key.strip_prefix("agent:")?.split_once(':')?;
    (!ns.is_empty()).then(|| decode(ns))
}
