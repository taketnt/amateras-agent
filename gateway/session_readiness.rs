use super::session_contract::{AuthorityRefusal, SessionActor, SessionResult};
use serde_json::{json, Value};
pub trait ProfileProbe {
    fn matches(&self, profile: &str, home: &str) -> bool;
    fn configured(&self, home: &str) -> Result<bool, String>;
    fn runtime(&self, home: &str, provider: Option<&str>) -> Result<Value, Value>;
}
pub fn readiness(
    profile: &str,
    actor: &SessionActor,
    params: &Value,
    runtime: bool,
    probe: &impl ProfileProbe,
) -> SessionResult<Value> {
    if actor.profile_id != profile || !actor.capabilities.contains("session:create") {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    let invalid = || AuthorityRefusal::new("invalid_params");
    for (k, v) in params.as_object().ok_or_else(invalid)? {
        if !v.is_string() || !(k == "profile" || runtime && k == "provider") {
            return Err(invalid());
        }
    }
    if params["profile"]
        .as_str()
        .is_some_and(|name| !name.is_empty() && !probe.matches(name, profile))
    {
        return Err(AuthorityRefusal::new("profile_mismatch"));
    }
    if runtime {
        return Ok(probe
            .runtime(
                profile,
                params["provider"].as_str().filter(|s| !s.is_empty()),
            )
            .unwrap_or_else(|failure| failure));
    }
    Ok(match probe.configured(profile) {
        Ok(flag) => json!({"provider_configured":flag}),
        Err(e) => json!({"ok":false,"error":e}),
    })
}

crate::native::inputs::fields! {
    Params {
        profile,
        provider || null,
    }
}

crate::native::inputs::required! {
    Params {
        profile,
    }
}

crate::native::inputs::checks! {
    Params {
        has_profile ["profile"] truthy,
    }
}
