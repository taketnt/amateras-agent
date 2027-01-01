//! Profile lookup for inbound messages and deferred completion events.
use super::{session_authorities::SessionAuthorities, session_identity::RoutingIdentity};
use std::path::{Path, PathBuf};

pub fn resolve_profile_home_for_source<T>(
    owners: &SessionAuthorities<T>,
    active: &str,
    identity: Option<&RoutingIdentity>,
    explicit: Option<&str>,
    routed: Option<&str>,
    retiring: impl Fn(&T) -> bool,
) -> Result<PathBuf, &'static str> {
    let served = owners.local_bots(retiring);
    let lookup = |name: &str| {
        served
            .iter()
            .find(|p| p.name == name && p.problem.is_none() && !p.retiring)
            .map(|p| p.home.clone())
    };
    if let Some(id) = identity {
        if lookup(&id.transport_profile).as_deref() != Some(id.authorization_home.as_path())
            || lookup(&id.runtime_profile).as_deref() != Some(id.runtime_home.as_path())
        {
            return Err("unserved profile identity");
        }
        return Ok(id.runtime_home.clone());
    }
    let active = if active.trim().is_empty() {
        "default"
    } else {
        active.trim()
    };
    let name = [explicit, routed]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or(active);
    if let Some(home) = lookup(name) {
        return Ok(home);
    }
    if !owners.multiplexed && served.iter().all(|p| p.name != name) {
        return lookup(active).ok_or("launch profile unavailable");
    }
    Err("profile route refused")
}
pub fn completion_event_scope_or_refuse<T, R>(
    owners: &SessionAuthorities<T>,
    active: &str,
    identity: Option<&RoutingIdentity>,
    profile: Option<&str>,
    retiring: impl Fn(&T) -> bool,
    run: impl FnOnce(&Path, &T) -> R,
) -> Option<R> {
    let home =
        resolve_profile_home_for_source(owners, active, identity, profile, None, retiring).ok()?;
    Some(run(&home, owners.for_home(&home)?))
}

crate::native::inputs::selectors! {
    @module alternatives;
    Evt {
        session_key_or_session_id ["session_key", "session_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Evt {
        session_id,
        session_key,
    }
}
