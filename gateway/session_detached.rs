//! Route keys for background completions. Profiles and ownership are resolved by the caller.
use crate::persistence::authority::admissions::{AdmissionRepository, AdmissionStatus, ResultRow};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub fn detached_route_of(source: &Value) -> Option<&str> {
    source["detached_route"].as_str()
}
pub fn detached_key(route: &str, session_id: &str) -> String {
    let mut parts = route.split(':');
    let profile = match (parts.next(), parts.next()) {
        (Some("agent"), Some(p)) => p,
        _ => "main",
    };
    format!("agent:{profile}:detached:{session_id}")
}
pub fn detached_session_id(key: &str) -> Option<&str> {
    let mut parts = key.split(':');
    if parts.next()? != "agent" || parts.next()?.is_empty() || parts.next()? != "detached" {
        return None;
    }
    let id = parts.next()?;
    (!id.is_empty() && parts.next().is_none()).then_some(id)
}
pub fn own_detached_key(key: &str, session_id: &str) -> bool {
    detached_session_id(key) == Some(session_id)
}
pub fn detach(source: &Value, route: &str, session_id: &str) -> Option<Value> {
    if !source.is_object() || detached_route_of(source).is_some_and(|s| !s.is_empty()) {
        return None;
    }
    let key = detached_key(route, session_id);
    if !own_detached_key(&key, session_id) {
        return None;
    }
    let mut copy = source.clone();
    copy["detached_route"] = json!(key);
    copy["message_id"] = Value::Null;
    Some(copy)
}
pub fn lane_source(source: &Value) -> Value {
    let mut copy = source.clone();
    if detached_route_of(source).is_some() {
        copy["detached_route"] = Value::Null
    }
    copy
}
pub fn drop_owner_hints(hints: &mut BTreeMap<String, String>, key: &str) {
    hints.retain(|_, v| v.as_str() != key)
}
pub fn running_key(route: &str, session_id: &str, running: &BTreeSet<String>) -> String {
    let key = detached_key(route, session_id);
    if running.contains(&key) {
        key
    } else {
        route.into()
    }
}
/// Return eligible routes; scheduling is separate and never triggered here.
pub fn recover_detached_sessions(
    repo: &impl AdmissionRepository,
    pending: &BTreeSet<String>,
    mounted: &BTreeSet<String>,
    mut restore: impl FnMut(&str) -> Option<String>,
) -> ResultRow<Vec<String>> {
    let mut candidates = Vec::new();
    for sid in pending {
        if mounted.contains(sid) {
            continue;
        }
        let rows = repo.list(sid, true)?;
        if !rows.iter().any(|row| row.status == AdmissionStatus::Queued)
            || rows.iter().any(|row| {
                matches!(
                    row.status,
                    AdmissionStatus::Unknown | AdmissionStatus::Started
                )
            })
        {
            continue;
        }
        if restore(sid).is_some_and(|key| own_detached_key(&key, sid)) {
            candidates.push(sid.clone())
        }
    }
    Ok(candidates)
}
/// Only consider an already verified, live owner in the original route's profile.
pub fn follow_detached_pin(
    event: &Value,
    current_owner: &str,
    verified_owner: Option<&str>,
    mounted: &BTreeMap<String, String>,
) -> Value {
    let mut result = event.clone();
    let Some(key) = event["session_key"].as_str().filter(|s| !s.is_empty()) else {
        return result;
    };
    if let Some(sid) = detached_session_id(key) {
        if let Some(route) = mounted
            .get(sid)
            .filter(|route| detached_key(route, sid) == key)
        {
            result["session_key"] = json!(route)
        }
        return result;
    }
    if event["parent_session_id"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty())
    {
        return result;
    }
    if let Some(sid) = verified_owner.filter(|s| !s.is_empty() && *s != current_owner) {
        let routed = detached_key(key, sid);
        if mounted.get(sid) == Some(&routed) && own_detached_key(&routed, sid) {
            result["session_key"] = json!(routed)
        }
    }
    result
}

crate::native::inputs::fields! {
    @module option_inputs;
    Evt {
        parent_session_id || "",
        session_key || "",
    }
    First {
        origin_session_id,
        session_key || "",
    }
    Routed {
        session_key || "",
    }
}

crate::native::inputs::normalized! {
    Evt {
        parent_session_id_strip ["parent_session_id"] trim true true => "",
    }
}
