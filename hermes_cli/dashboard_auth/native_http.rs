use super::base::Principal;
use crate::hermes_cli::web_server::Matched;
use serde_json::Value;
pub fn check_profile_scope(p: &Principal, m: &Matched, body: Option<&Value>) -> Result<(), u16> {
    let Some(own) = p.profile.as_deref() else {
        return Ok(());
    };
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
