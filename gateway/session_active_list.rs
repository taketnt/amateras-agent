//! Active sessions in an actor-authorized snapshot, rechecked against current mounts.
use crate::persistence::{
    conversation::sessions::{LiveListingRow, PendingAdmissionRef, INTERNAL_LISTING_SOURCES},
    core::errors::AuthorityRefusal,
};
use serde_json::{json, Value};
pub struct LiveEntry<'a> {
    pub row: &'a LiveListingRow,
    pub pending: &'a [PendingAdmissionRef],
    pub running: bool,
    pub closed: bool,
    pub waiting_controls: bool,
    pub open_requests: bool,
    pub mount_generation: u64,
}
pub fn status(entry: &LiveEntry<'_>) -> &'static str {
    if entry.running {
        if entry.waiting_controls || entry.open_requests {
            "waiting"
        } else {
            "working"
        }
    } else if entry.pending.iter().any(|r| r.status == "queued") {
        "starting"
    } else {
        "idle"
    }
}
pub fn active_list(
    params: &Value,
    profile: &str,
    capabilities: &[&str],
    retiring: bool,
    entries: &[LiveEntry<'_>],
    current_mount: impl Fn(&str) -> Option<u64>,
) -> Result<Value, AuthorityRefusal> {
    if params.as_object().is_none_or(|m| {
        m.keys()
            .any(|k| !matches!(k.as_str(), "profile" | "current_session_id"))
    }) {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    if !capabilities.contains(&"session:read")
        || params.get("profile").is_some_and(|v| v != profile)
    {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    if retiring {
        return Ok(json!({"sessions":[]}));
    }
    let mut rows = vec![];
    for entry in entries {
        let row = entry.row;
        let id = row.id.0.as_str();
        if entry.closed
            || row.hidden
            || INTERNAL_LISTING_SOURCES.contains(&row.source.as_str())
            || current_mount(id) != Some(entry.mount_generation)
        {
            continue;
        }
        let turn = if entry.running {
            entry
                .pending
                .iter()
                .filter(|p| p.status == "started")
                .filter_map(|p| p.started_at)
                .min_by(f64::total_cmp)
        } else {
            None
        };
        rows.push(
            json!({"current":params["current_session_id"]==id,"id":id,"session_key":id,
            "last_active":row.ended_at.unwrap_or(row.started_at),"started_at":row.started_at,
            "message_count":row.message_count,"model":row.model.as_deref().unwrap_or_default(),
            "preview":"","title":row.title.as_deref().unwrap_or_default(),"source":row.source,
            "status":status(entry),"turn_started_at":turn}),
        );
    }
    Ok(json!({"sessions":rows}))
}

crate::native::inputs::fields! {
    Params {
        current_session_id || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        ended_at,
        message_count || 0,
        model || "",
        source,
        started_at || 0,
        title || "",
    }
}

crate::native::inputs::required! {
    Row {
        status,
    }
}
