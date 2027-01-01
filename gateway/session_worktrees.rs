//! Resolve visible checkouts from the authorized conversation tip.
use super::session_contract::{AuthorityRefusal, SessionActor, SessionRef, SessionResult};
use crate::{
    agent::session_worktrees::{head_branch, main_checkout, stored_entries},
    persistence::{
        conversation::{lineage::LineageRepository, sessions::SessionRepository},
        core::identity::SessionId,
        workers::vocabulary::WORKTREES_MODEL_CONFIG_KEY,
    },
};
use serde_json::{json, Value};
use std::path::Path;
fn unavailable<E>(_: E) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
pub fn session_worktrees(
    actor: &SessionActor,
    target: &SessionRef,
    params: &Value,
    sessions: &impl SessionRepository,
    lineage: &impl LineageRepository,
    readable_target: impl FnOnce(&SessionActor, &SessionRef, &Value) -> SessionResult<SessionId>,
) -> SessionResult<Value> {
    if target.session_id.is_empty()
        || params.as_object().is_none_or(|p| {
            p.keys()
                .any(|k| !matches!(k.as_str(), "profile" | "session_id"))
        })
    {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    actor.require(target, "session:read")?;
    let tip = lineage
        .tip(readable_target(actor, target, params)?)
        .map_err(unavailable)?;
    let raw = sessions
        .get_model_config_value(tip, WORKTREES_MODEL_CONFIG_KEY.into(), Value::Null)
        .map_err(unavailable)?;
    let mut rows = vec![];
    for entry in stored_entries(&raw) {
        let path = Path::new(entry["path"].as_str().unwrap_or_default());
        if !path.is_dir() {
            continue;
        }
        let field = |k: &str| entry[k].as_str().filter(|v| !v.is_empty());
        rows.push(json!({"path":path,"branch":head_branch(path),"repo":main_checkout(path,&[]),"subagent_id":field("subagent_id"),"goal":field("goal")}));
    }
    Ok(json!({"worktrees":rows}))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        goal,
        subagent_id,
    }
}

crate::native::inputs::required! {
    Entry {
        path,
    }
}
