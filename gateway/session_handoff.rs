//! Handoff RPCs share the coordination repository's atomic settlement fence.
use super::{
    handoff_target::{resolve_handoff_home, HandoffProfile},
    session_contract::{AuthorityRefusal, SessionActor, SessionRef, SessionResult},
};
use crate::persistence::{
    authority::coordination::{CoordinationRepository, HandoffStatus},
    core::{errors::PersistenceError, identity::SessionId},
};
use serde_json::{json, Value};
fn refusal(reason: &str) -> AuthorityRefusal {
    let detail=match reason{
"session_busy"=>Some("wait for the current turn to finish, then retry the handoff"),
"unknown_execution"=>Some("a turn did not finish when Amateras restarted; send /discard or resume it first, then retry the handoff"),
_=>None};
    AuthorityRefusal::with_context(reason, None, detail)
}
fn stored(error: PersistenceError) -> AuthorityRefusal {
    refusal(error.refusal_reason().unwrap_or("storage_unavailable"))
}
fn session(
    actor: &SessionActor,
    target: &SessionRef,
    params: &Value,
    extra: &str,
    cap: &str,
) -> SessionResult<SessionId> {
    let invalid = || refusal("invalid_params");
    let obj = params.as_object().ok_or_else(invalid)?;
    if target.session_id.is_empty()
        || obj.keys().any(|k| {
            !matches!(k.as_str(), "session_id" | "profile") && (extra.is_empty() || k != extra)
        })
        || obj
            .get("session_id")
            .is_some_and(|v| v.as_str() != Some(target.session_id.as_str()))
        || obj
            .get("profile")
            .is_some_and(|v| v.as_str() != Some(target.profile_id.as_str()))
    {
        return Err(invalid());
    }
    actor.require(target, cap)?;
    Ok(target.session_id.clone().into())
}
pub fn check_settled(repo: &impl CoordinationRepository, id: &SessionId) -> SessionResult<()> {
    repo.check_handoff_settled(id).map_err(stored)
}
pub fn request<P: HandoffProfile>(
    repo: &impl CoordinationRepository,
    profile: &P,
    actor: &SessionActor,
    target: &SessionRef,
    params: &Value,
    busy: bool,
    home_name: impl FnOnce(&P::Home) -> String,
) -> SessionResult<Value> {
    let id = session(actor, target, params, "platform", "session:control")?;
    let platform = params["platform"]
        .as_str()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            AuthorityRefusal::with_context(
                "invalid_params",
                Some("platform"),
                Some("platform required"),
            )
        })?
        .to_lowercase();
    if busy {
        return Err(refusal("session_busy"));
    }
    let home=resolve_handoff_home(profile,&platform).map_err(|e|{
let message=match e.reason{
"unknown_platform"=>format!("unknown platform '{platform}'"),
"platform_not_enabled"=>format!("platform '{platform}' is not configured/enabled in the gateway"),
_=>format!("no home channel configured for {platform}; set one with /sethome on the destination chat first")};
AuthorityRefusal::with_context("invalid_params",Some("platform"),Some(&message))})?;
    if !repo.request_handoff(&id, &platform, true).map_err(stored)? {
        return Err(AuthorityRefusal::with_context(
            "session_busy",
            Some("handoff"),
            Some("a handoff of this session is already in flight; wait for it to settle"),
        ));
    }
    Ok(
        json!({"queued":true,"session_key":target.session_id,"platform":platform,"home_name":home_name(home)}),
    )
}
pub fn state(
    repo: &impl CoordinationRepository,
    actor: &SessionActor,
    target: &SessionRef,
    params: &Value,
) -> SessionResult<Value> {
    let id = session(actor, target, params, "", "session:read")?;
    Ok(match repo.get_handoff(&id).map_err(stored)? {
        Some(r) => {
            json!({"state":r.state.as_str(),"platform":r.platform.unwrap_or_default(),"error":r.error.unwrap_or_default()})
        }
        None => json!({"state":"","platform":"","error":""}),
    })
}
pub fn fail(
    repo: &impl CoordinationRepository,
    actor: &SessionActor,
    target: &SessionRef,
    params: &Value,
) -> SessionResult<Value> {
    let id = session(actor, target, params, "error", "session:control")?;
    let reason: String = params["error"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("handoff failed")
        .chars()
        .take(500)
        .collect();
    let failed = repo
        .fail_handoff(&id, &reason, Some(vec![HandoffStatus::Pending]))
        .map_err(stored)?;
    let current = if failed {
        "failed"
    } else {
        repo.get_handoff(&id)
            .map_err(stored)?
            .map_or("", |r| r.state.as_str())
    };
    Ok(json!({"failed":failed,"state":current}))
}

crate::native::inputs::fields! {
    Params {
        error,
        platform,
    }
}
