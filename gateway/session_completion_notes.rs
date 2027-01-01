//! Decide whether a completion is a note or needs the host to resume a turn.
//! No model is started by this module.
use crate::{
    persistence::{conversation::messages::MessageRepository, core::identity::SessionId},
    session_rules::display_kinds::notice_presentation,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const UNATTENDED_WAKE_LIMIT: u8 = 3;
#[derive(Default)]
pub struct Live {
    pub watched: bool,
    pub archived_by_user: bool,
    pub closed_by_user: bool,
    pub unattended_wakes: u8,
}
fn descriptor(row: &Value) -> Option<(&Value, String)> {
    let payload = &row["payload"];
    let local = &payload["local_automation_v1"];
    let d = if local.is_null() {
        &payload["native_text_v1"]["automation"]
    } else {
        local
    };
    let identity: Value = serde_json::from_str(d["identity"].as_str()?).ok()?;
    let producer = identity[0].as_str()?;
    if producer == "plugin-card"
        || (!local.is_null()
            && matches!(
                producer,
                "async_delegation"
                    | "completion"
                    | "watch_match"
                    | "watch_disabled"
                    | "cron"
                    | "kanban-wake"
            ))
    {
        Some((d, producer.to_owned()))
    } else {
        None
    }
}
pub fn reopens_at_claim(live: &Live, row: &Value) -> bool {
    descriptor(row)
        .is_none_or(|(_, p)| p == "kanban-wake" && (live.watched || !live.archived_by_user))
}
pub fn should_note(live: &mut Live, row: &Value) -> bool {
    let entry = descriptor(row);
    if live.watched || (entry.is_none() && row["payload"].get("local_automation_v1").is_none()) {
        live.unattended_wakes = 0
    }
    let Some((d, p)) = entry else { return false };
    if matches!(p.as_str(), "plugin-card" | "cron") {
        return true;
    }
    if live.watched {
        return false;
    }
    let kanban = p == "kanban-wake";
    if live.archived_by_user || (!kanban && live.closed_by_user) {
        return true;
    }
    if d["wakes_parent"] == true {
        if live.unattended_wakes >= UNATTENDED_WAKE_LIMIT {
            return true;
        }
        live.unattended_wakes += 1;
        return false;
    }
    !kanban && d["resumes_parent"] != true
}
#[derive(Debug)]
pub enum NoteError<E> {
    InvalidAdmission,
    Store(E),
}
/// Call once per claim under the FIFO gate. A failed write is safe to retry by admission id.
pub fn note_if_unviewed<R: MessageRepository>(
    repo: &R,
    target: SessionId,
    live: &mut Live,
    row: &Value,
) -> Result<bool, NoteError<R::Error>> {
    if !should_note(live, row) {
        return Ok(false);
    }
    let Some((d, _)) = descriptor(row) else {
        return Ok(false);
    };
    let (Some(id), Some(body)) = (
        row["admission_id"].as_str(),
        row["payload"]["text"].as_str(),
    ) else {
        return Err(NoteError::InvalidAdmission);
    };
    let ids: BTreeSet<_> = d["identities"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(std::iter::once(&d["identity"]))
        .filter_map(Value::as_str)
        .collect();
    let mut meta = notice_presentation(Some(&json!({"completion_note":ids})));
    for key in ["display_text", "notification_category", "plugin_card"] {
        if let Some(v) = d.get(key) {
            meta[key] = v.clone()
        }
    }
    repo.append_completion_note(
        target,
        id.into(),
        body.into(),
        d["display_kind"]
            .as_str()
            .unwrap_or("internal_notification")
            .into(),
        meta.as_object()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect(),
    )
    .map_err(NoteError::Store)?;
    Ok(true)
}

crate::native::inputs::fields! {
    Payload {
        local_automation_v1,
        native_text_v1 || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        display_kind => "internal_notification",
        identities,
        resumes_parent,
        wakes_parent,
    }
}

crate::native::inputs::required! {
    Descriptor {
        display_text,
        identity,
        plugin_card,
    }
    Local {
        identity,
    }
    Native {
        identity,
    }
    Row {
        admission_id,
        payload,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Descriptor {
        plugin_card ["plugin_card"],
    }
}
