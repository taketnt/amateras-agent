//! End a disconnected viewer only while the bound session is still idle.
use super::session_contract::{AuthorityRefusal, SessionResult};
use crate::persistence::{
    authority::bindings::SessionBindingRepository,
    conversation::sessions::SessionRepository,
    core::{errors::PersistenceError, fences::AuthorityEpoch, identity::SessionId},
};
pub const ACP_END_REASON: &str = "acp_disconnect";
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn end(
    bindings: &impl SessionBindingRepository,
    epoch: AuthorityEpoch,
    sid: &SessionId,
    subscribed: bool,
    viewer_reason: Option<&str>,
) -> SessionResult<bool> {
    if subscribed {
        return Ok(false);
    }
    let receipt = match bindings.receipt(sid) {
        Ok(v) => v,
        Err(PersistenceError::AuthorityRefusal(_)) => return Ok(false),
        Err(_) => return Err(storage()),
    };
    let reason = if receipt.policy.get("source").and_then(|v| v.as_str()) == Some("acp") {
        ACP_END_REASON
    } else if let Some(reason) = viewer_reason.filter(|r| !r.trim().is_empty()) {
        reason
    } else {
        return Ok(false);
    };
    if &receipt.session_id != sid
        || receipt
            .entry
            .get("session_id")
            .and_then(|v| v.as_str())
            .is_none_or(str::is_empty)
    {
        return Ok(false);
    }
    match bindings.end_idle(epoch, sid, &receipt.current_target(), reason) {
        Ok(n) => Ok(n > 0),
        Err(PersistenceError::AuthorityRefusal(_)) => Ok(false),
        Err(_) => Err(storage()),
    }
}
pub fn end_idle_acp_session(
    bindings: &impl SessionBindingRepository,
    epoch: AuthorityEpoch,
    sid: &SessionId,
    subscribed: bool,
) -> SessionResult<bool> {
    end(bindings, epoch, sid, subscribed, None)
}
pub fn end_idle_viewer_session(
    bindings: &impl SessionBindingRepository,
    epoch: AuthorityEpoch,
    sid: &SessionId,
    subscribed: bool,
    reason: &str,
) -> SessionResult<bool> {
    end(bindings, epoch, sid, subscribed, Some(reason))
}
pub fn reopen_if_reattached(
    bindings: &impl SessionBindingRepository,
    sessions: &impl SessionRepository,
    sid: &SessionId,
    ended: bool,
    subscribed: bool,
) -> SessionResult<bool> {
    if ended && subscribed {
        let receipt = bindings.receipt(sid).map_err(|_| storage())?;
        if &receipt.session_id != sid
            || receipt
                .entry
                .get("session_id")
                .and_then(|v| v.as_str())
                .is_none_or(str::is_empty)
        {
            return Err(storage());
        }
        sessions
            .reopen(receipt.current_target())
            .map_err(|_| storage())?;
    }
    Ok(ended)
}
pub fn end_idle_acp_sessions(
    bindings: &impl SessionBindingRepository,
    epoch: AuthorityEpoch,
    subscribed: impl Fn(&SessionId) -> bool,
) -> SessionResult<usize> {
    let mut count = 0;
    for sid in bindings.acp_session_ids().map_err(|_| storage())? {
        if end_idle_acp_session(bindings, epoch, &sid, subscribed(&sid))? {
            count += 1
        }
    }
    Ok(count)
}
