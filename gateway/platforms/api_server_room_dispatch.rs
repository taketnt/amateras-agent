//! Validate all coordinates before allocating a room conversation.
use super::api_server_room_grants::{
    digest, identifier, room_grant_token, Reply, RoomGrants, IDENTITY,
};
use crate::persistence::gateway::hosted_rooms::HostedRoomRepository;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
const INVALID: (u16, &str) = (403, "invalid_room_dispatch");
pub fn member_session_id(dispatch: &Value) -> Result<String, (u16, &'static str)> {
    let mut keys = vec![];
    for k in ["home_install_id", "room_id", "member_id", "target_profile"] {
        if !identifier(&dispatch[k]) {
            return Err(INVALID);
        }
        keys.push(dispatch[k].as_str().ok_or(INVALID)?)
    }
    Ok(format!(
        "room_{}",
        &format!("{:x}", Sha256::digest(keys.join("\0")))[..32]
    ))
}
pub fn normalize_room_dispatch(
    grants: &RoomGrants<'_>,
    store: &dyn HostedRoomRepository,
    authorization: &str,
    key: &str,
    body: &Value,
    now: f64,
) -> Reply {
    if room_grant_token(authorization).is_none() {
        if body.get("hosted_room_dispatch").is_some()
            || body.get("_room_execution_policy").is_some()
            || authorization
                .split_whitespace()
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("HermesRoom"))
        {
            return Err((403, "room_grant_required"));
        }
        return Ok(body.clone());
    }
    if !body.as_object().is_some_and(|o| {
        o.keys()
            .all(|k| matches!(k.as_str(), "input" | "hosted_room_dispatch"))
    }) {
        return Err((400, "invalid_room_dispatch"));
    }
    let claims = grants.room_run_claims(authorization, "dispatch", now)?;
    let d = &body["hosted_room_dispatch"];
    if d.as_object().is_none_or(|o| o.len() != 17)
        || d["protocol_version"] != 2
        || d["protocol_version"] != claims["version"]
        || IDENTITY.iter().any(|&k| d[k] != claims[k])
        || d["target_profile"] != grants.profile
        || d["target_install_id"] != grants.installation
        || ["task_id", "cancellation_scope_id", "trace_id"]
            .iter()
            .any(|&k| !identifier(&d[k]))
        || ["source_event_seq", "execution_generation"]
            .iter()
            .any(|&k| d[k].as_i64().is_none_or(|g| g < 1))
        || !digest(&d["prompt_digest"])
    {
        return Err(INVALID);
    }
    let policy = grants
        .require_unchanged_policy(&claims)
        .map_err(|_| (403, "room_execution_policy_changed"))?;
    if policy["policy_digest"] != d["execution_policy_digest"] {
        return Err((403, "room_execution_policy_changed"));
    }
    if grants.catalog["catalog_digest"] != d["capability_digest"] {
        return Err((403, "room_capability_catalog_changed"));
    }
    let prompt = d["prompt"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256 * 1024 && !s.contains('\0'))
        .ok_or(INVALID)?;
    if !body["input"].is_null() && body["input"] != prompt {
        return Err(INVALID);
    }
    let hash = format!("{:x}", Sha256::digest(prompt));
    if d["prompt_digest"] != hash.as_str() {
        return Err(INVALID);
    }
    let task = d["task_id"].as_str().ok_or(INVALID)?;
    if key.trim() != format!("room:{task}:{}", d["execution_generation"]) {
        return Err(INVALID);
    }
    let sid = member_session_id(d)?;
    let title = format!("Group: {}", d["room_id"].as_str().ok_or(INVALID)?);
    let session = store
        .ensure_room_member_session(&sid, &title)
        .map_err(|_| (503, "room_session_store_unavailable"))?;
    if session.is_empty() {
        return Err(INVALID);
    }
    Ok(
        json!({"input":prompt,"session_id":session,"hosted_room_dispatch":d,"_room_execution_policy":policy}),
    )
}

crate::native::inputs::fields! {
    @module option_inputs;
    Body {
        hosted_room_dispatch,
        input,
    }
}
