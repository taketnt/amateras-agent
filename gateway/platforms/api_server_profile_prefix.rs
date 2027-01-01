//! Resolve a profile only among the gateway's explicitly served profiles.
use serde_json::{json, Value};
pub const DEFAULT_PROFILE_HANDLE: &str = "amateras";
pub const UNKNOWN_PROFILE_ERROR: &str = "Unknown or unconfigured profile";
pub const UNKNOWN_PROFILE_CODE: &str = "profile_unknown";
pub fn unknown_profile_body() -> Value {
    json!({"error":UNKNOWN_PROFILE_ERROR,"code":UNKNOWN_PROFILE_CODE})
}
pub fn rejection_response(raw: &str, handle_free: bool) -> Value {
    if raw.trim().eq_ignore_ascii_case(DEFAULT_PROFILE_HANDLE) && !handle_free {
        json!({"error":{"message":format!("Profile '{DEFAULT_PROFILE_HANDLE}' exists on this host but this gateway does not serve it"),"code":"profile_not_served"}})
    } else {
        unknown_profile_body()
    }
}
pub fn resolve_request_profile(
    raw: &str,
    served: &[String],
    multiplex: bool,
    handle_free: bool,
) -> Result<Option<String>, Value> {
    let profile = raw.trim().to_lowercase();
    if profile.is_empty() {
        return Ok(None);
    }
    if profile.contains(['/', '\\', '\0']) || matches!(profile.as_str(), "." | "..") {
        return Err(unknown_profile_body());
    }
    let target = if served.contains(&profile) {
        profile
    } else if profile == DEFAULT_PROFILE_HANDLE
        && handle_free
        && served.iter().any(|s| s == "default")
    {
        "default".into()
    } else {
        return Err(rejection_response(raw, handle_free));
    };
    Ok(multiplex.then_some(target))
}

crate::native::inputs::selectors! {
    @module membership;
    Served {
        default_field ["default"],
    }
}
