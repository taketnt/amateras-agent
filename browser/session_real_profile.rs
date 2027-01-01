//! Existing sign-ins, cookies and browser profile copies are never imported.
use serde_json::Value;
pub fn real_profile_key(home: &str) -> String {
    format!("amateras-real-profile@{home}")
}
pub fn real_profile_fallback_note() -> &'static str {
    "Existing sign-ins are unavailable. This session requires an isolated browser."
}
pub fn sandbox_fallback_note() -> &'static str {
    "The sandbox uses a separate browser without existing sign-ins."
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileChoice {
    Fresh,
    IsolatedFallback,
    SandboxFallback,
}
pub fn served_choice(config: &Value, sandbox: bool) -> Result<ProfileChoice, &'static str> {
    match config["browser"].get("use_real_profile") {
        None | Some(Value::Bool(false)) => Ok(ProfileChoice::Fresh),
        Some(Value::Bool(true)) if sandbox => Ok(ProfileChoice::SandboxFallback),
        Some(Value::Bool(true)) => Ok(ProfileChoice::IsolatedFallback),
        _ => Err("unreadable browser profile settings"),
    }
}
/// Any change or loss of consent invalidates the previously observed session.
pub fn may_reuse(
    session: &Value,
    previous: ProfileChoice,
    current: Result<ProfileChoice, &'static str>,
) -> bool {
    current == Ok(previous)
        && session["features"]["isolated"] == true
        && session["features"]["real_profile"] != true
        && session.get("real_profile_choice").is_none()
}

crate::native::inputs::fields! {
    Msg {
        id,
        result || {},
    }
}

pub const LOCK_TIMEOUT_S: f64 = 30.0;
pub const MIN_SURVIVING_COOKIE_SHARE: f64 = 0.1;
pub const CHROME_EPOCH_OFFSET_S: u64 = 11644473600;
pub const JAR_QUERY_TIMEOUT_S: f64 = 10.0;

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Saved {
        use_real_profile,
    }
}

crate::native::inputs::checks! {
    Saved {
        has_use_real_profile ["use_real_profile"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_reuse_changed_or_signed_in_profile() {
        let old = ProfileChoice::Fresh;
        let isolated = serde_json::json!({"features":{"isolated":true}});
        assert!(may_reuse(&isolated, old, Ok(old)));
        assert!(!may_reuse(&isolated, old, Err("unavailable")));
        let changed = served_choice(
            &serde_json::json!({"browser":{"use_real_profile":true}}),
            false,
        );
        assert!(!may_reuse(&isolated, old, changed));
        assert!(!may_reuse(
            &serde_json::json!({"features":{"isolated":true,"real_profile":true}}),
            old,
            Ok(old)
        ));
    }
}
