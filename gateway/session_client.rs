//! Display labels are not credentials or capabilities.
pub use super::session_surface::normalized_client;
use serde_json::Value;
pub const CLIENT_KINDS: [&str; 4] = ["desktop", "webapp", "tui", "mobile"];
pub fn client_problem(v: &Value) -> Option<&'static str> {
    if !v.is_object()
        || v.get("name").is_none()
        || !v
            .as_object()?
            .keys()
            .all(|s| matches!(s.as_str(), "name" | "version" | "kind"))
    {
        return Some("must be an object with a name and an optional version and kind");
    }
    let s = v["name"].as_str().unwrap_or("");
    if !(1..=64).contains(&s.len())
        || !s.as_bytes()[0].is_ascii_alphanumeric()
        || !s.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-')
        })
    {
        return Some("name must be 1-64 characters of a-z, 0-9, \".\", \"_\" or \"-\", starting with a letter or digit");
    }
    if v.get("version").is_some_and(|x| {
        !x.as_str()
            .is_some_and(|s| (1..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_graphic()))
    }) {
        return Some("version must be 1-64 printable ASCII characters without spaces");
    }
    if v.get("kind").is_some_and(|x| {
        !x.as_str()
            .is_some_and(|s| (1..=32).contains(&s.chars().count()))
    }) {
        return Some("kind must be a string of 1-32 characters");
    }
    None
}
pub fn client_kind(v: &Value) -> Option<&str> {
    v["kind"]
        .as_str()
        .filter(|kind| CLIENT_KINDS.contains(kind))
}
pub fn policy_client(policy: &Value) -> Option<Value> {
    let request: Value = serde_json::from_str(policy["request_json"].as_str()?).ok()?;
    normalized_client(&request["client"]).ok()
}

crate::native::patterns::compiled!(NAME_PATTERN, r#"\A(?:[a-z0-9][a-z0-9._-]{0,63})\z"#);

crate::native::patterns::compiled!(VERSION_PATTERN, r#"\A(?:[!-~]{1,64})\z"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        kind,
    }
}

crate::native::inputs::required! {
    Value {
        kind,
        name,
        version,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Value {
        kind ["kind"],
        name ["name"],
        version ["version"],
    }
}
