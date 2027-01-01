//! Cron inbox projection and read state for a profile-bound repository.
use super::session_contract::{AuthorityRefusal, SessionActor, SessionRef, SessionResult};
use crate::{
    cron::inbox::INBOX_MARKER,
    persistence::conversation::sessions::{SessionRecord, SessionRepository},
};
use serde_json::{json, Value};
pub const LIST_LIMIT: u64 = 50;
pub const LIST_MAX: u64 = 200;
pub const CONTINUED: &str = "cron_inbox_continued";
pub fn continuing_surface(
    actor: &SessionActor,
    desktop_local: bool,
    identity: &Value,
    internal_provider: &str,
) -> &'static str {
    let native = identity["native_bootstrap"] == true && identity["relayed_login"] != true;
    if desktop_local
        || (!native
            && identity["provider"] != internal_provider
            && actor.capabilities.contains("session:operator"))
    {
        "gui"
    } else {
        "cli"
    }
}
pub fn item_from_record(record: &SessionRecord, unread_when_active: bool) -> Option<Value> {
    let marker = record.model_config.get(INBOX_MARKER)?.as_object()?;
    let continued = record
        .model_config
        .get(CONTINUED)
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let field = |k: &str| marker.get(k).and_then(Value::as_str).unwrap_or("");
    let id = field("job_id");
    let name = field("job_name");
    Some(
        json!({"session_id":record.session_id.to_string(),"job_id":id,"job_name":if name.is_empty(){id}else{name},
"delivered_at":marker.get("delivered_at").and_then(Value::as_f64).unwrap_or_default(),"preview":field("preview"),
"unread":if continued{record.last_read_at==Some(0.0)}else{unread_when_active},"running":record.ended_at.is_none()&&!continued}),
    )
}
fn unavailable<E>(_: E) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
pub fn list_items(
    repo: &impl SessionRepository,
    actor: &SessionActor,
    profile: &str,
    params: &Value,
) -> SessionResult<Value> {
    if actor.profile_id != profile || !actor.capabilities.contains("session:read") {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    let limit = params
        .get("limit")
        .map_or(Some(LIST_LIMIT), Value::as_u64)
        .filter(|v| (1..=LIST_MAX).contains(v))
        .ok_or_else(|| AuthorityRefusal::new("invalid_params"))?;
    let ids = repo
        .recent_model_config_key_ids(INBOX_MARKER.into(), LIST_MAX as i64)
        .map_err(unavailable)?;
    if ids.is_empty() {
        return Ok(json!({"items":[],"unread_count":0}));
    }
    let entries = repo
        .summaries_by_ids(ids.clone(), true, false)
        .map_err(unavailable)?;
    let mut items: Vec<_> = ids
        .iter()
        .filter_map(|id| entries.get(id))
        .filter_map(|e| item_from_record(&e.session, e.unread))
        .collect();
    let time = |x: &Value| x["delivered_at"].as_f64().unwrap_or_default();
    items.sort_by(|a, b| time(b).total_cmp(&time(a)));
    let count = items.iter().filter(|i| i["unread"] == true).count();
    items.truncate(limit as usize);
    Ok(json!({"items":items,"unread_count":count}))
}
pub fn mark_read(
    repo: &impl SessionRepository,
    actor: &SessionActor,
    target: &SessionRef,
    params: &Value,
) -> SessionResult<Value> {
    actor.require(target, "session:control")?;
    let invalid = || AuthorityRefusal::new("invalid_params");
    let id = params["session_id"]
        .as_str()
        .filter(|id| *id == target.session_id)
        .ok_or_else(invalid)?;
    let read = params
        .get("read")
        .map_or(Some(true), Value::as_bool)
        .ok_or_else(invalid)?;
    if repo
        .get(id.into())
        .map_err(unavailable)?
        .and_then(|r| item_from_record(&r, false))
        .is_none()
    {
        return Err(AuthorityRefusal::new("not_found"));
    }
    repo.set_read(id.into(), read).map_err(unavailable)?;
    Ok(json!({"session_id":id,"unread":!read}))
}

crate::native::inputs::fields! {
    Params {
        read => true,
        session_id,
    }
}

crate::native::inputs::required! {
    Item {
        delivered_at,
        unread,
    }
    Params {
        session_id,
    }
    Stored {
        cwd,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Marker {
        job_name_or_job_id ["job_name", "job_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        native_bootstrap,
        provider,
    }
    Marker {
        job_id || "",
    }
    Stored {
        source,
    }
}

crate::native::inputs::checks! {
    Identity {
        native_bootstrap_is_true ["native_bootstrap"] eq => true,
    }
    Stored {
        source_is_not_cron ["source"] ne => "cron",
    }
}
