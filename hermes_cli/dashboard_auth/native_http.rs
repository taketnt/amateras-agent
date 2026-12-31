use super::base::Principal;
use crate::hermes_cli::web_server::Matched;
use serde_json::Value;
pub fn check_profile_scope(p: &Principal, m: &Matched, body: Option<&Value>) -> Result<(), u16> {
    let Some(own) = p.profile.as_deref() else {
        return Ok(());
    };
    // A collection can default to all profiles. An ordinary scoped grant must
    // explicitly select its own home. Match the resolved pattern and method,
    // since profile names can also be "active" or "sessions".
    if let Some(key) = collection_selector(m.route) {
        if m.query.get(key).map(String::as_str) != Some(own) || own == "all" {
            return Err(403);
        }
    }
    if matches!(
        (m.route.method, m.route.pattern),
        (
            "POST",
            "/api/profiles" | "/api/profiles/active" | "/api/profiles/import"
        ) | ("PATCH" | "DELETE", "/api/profiles/{name}")
    ) {
        return Err(403);
    }
    for key in [
        "profile",
        "profile_id",
        "expected_profile",
        "target_profile",
        "source_profile",
    ] {
        for value in [m.query.get(key), m.path.get(key)].into_iter().flatten() {
            if value != own {
                return Err(403);
            }
        }
        if body
            .and_then(|v| v.get(key))
            .is_some_and(|v| !v.is_null() && v.as_str() != Some(own))
        {
            return Err(403);
        }
    }
    if m.route.pattern.starts_with("/api/profiles/") && m.path.get("name").is_some_and(|n| n != own)
    {
        return Err(403);
    }
    Ok(())
}

pub fn collection_selector(route: &crate::hermes_cli::web_server::Route) -> Option<&'static str> {
    match (route.method, route.pattern) {
        ("GET", "/api/profiles/sessions/sidebar") => Some("recents_profile"),
        ("GET", "/api/profiles/sessions" | "/api/profiles/projects/tree")
        | ("POST", "/api/profiles/sessions/pull-requests") => Some("profile"),
        _ => None,
    }
}
