//! Room RPC validation, actor-visible listing and local store operations.
use super::{
    hosted_rooms::{Rooms, MAX_LOG_LIMIT, MAX_ROOM_LIST_LIMIT, PROTOCOL_VERSION},
    session_controls::{denied, invalid, text, AuthorityConnection, ControlResult},
};
use crate::persistence::{
    core::errors::AuthorityRefusal,
    gateway::hosted_rooms::{HostedOwnerClaim, HostedPlacement},
};
use serde_json::{json, Value};
use std::collections::HashMap;
pub fn method_spec(method: &str) -> Option<(&'static str, &'static [&'static str])> {
    let spec: (&'static str, &'static [&'static str]) = match method {
        "groups.capabilities" => ("session:read", &[]),
        "groups.list" => ("session:read", &["limit", "offset", "include_disbanded"]),
        "groups.list_all" => ("session:read", &["limit", "offset", "include_disbanded"]),
        "groups.state" => ("session:read", &["room_id", "include_disbanded"]),
        "groups.log" => (
            "session:read",
            &["room_id", "since_seq", "limit", "include_disbanded"],
        ),
        "groups.create" => ("session:control", &["room_id", "name", "members"]),
        "groups.rename" => ("session:control", &["room_id", "event_id", "name"]),
        "groups.members.update" => (
            "session:control",
            &["room_id", "event_id", "expected_revision", "members"],
        ),
        "groups.context" => (
            "session:control",
            &[
                "room_id",
                "event_id",
                "purpose",
                "notes",
                "routing",
                "lead_member_id",
            ],
        ),
        "groups.disband" => ("session:control", &["room_id", "cancel_id"]),
        "groups.send" => ("session:submit", &["room_id", "event_id", "payload"]),
        "groups.attachment.upload" => (
            "session:submit",
            &[
                "room_id",
                "upload_id",
                "kind",
                "name",
                "mime",
                "data_base64",
            ],
        ),
        "groups.attachment.download" => ("session:read", &["room_id", "event_id", "attachment_id"]),
        "groups.stop" => ("session:control", &["room_id", "cancel_id"]),
        "groups.continue" => ("session:control", &["room_id", "discussion_event_id"]),
        "groups.retry" => (
            "session:control",
            &["room_id", "member_id", "task_id", "execution_generation"],
        ),
        "groups.discard" => (
            "session:control",
            &["room_id", "member_id", "task_id", "execution_generation"],
        ),
        "groups.approve" => (
            "session:approve",
            &[
                "room_id",
                "member_id",
                "task_id",
                "execution_generation",
                "choice",
                "request_id",
            ],
        ),
        "groups.peer.register" => (
            "session:control",
            &[
                "room_id",
                "member_id",
                "target_url",
                "target_profile",
                "grant",
                "catalog",
                "connection_id",
            ],
        ),
        "groups.peer.invite" => (
            "session:operator",
            &[
                "room_id",
                "home_install_id",
                "authority_gateway_id",
                "authority_epoch",
                "member_id",
                "ttl_seconds",
                "status_ttl_seconds",
            ],
        ),
        "groups.peer.revoke" => ("session:operator", &["grant"]),
        "groups.peer.seat" => (
            "session:operator",
            &["room_id", "member_id", "connection_id"],
        ),
        "groups.peer.reachable" => ("session:operator", &["connection_ids", "profiles"]),
        "profiles.list" => ("session:read", &["include_sessions"]),
        _ => return None,
    };
    Some(spec)
}
pub fn validate(c: &AuthorityConnection, method: &str, p: &Value) -> ControlResult<()> {
    let (cap, allowed) = method_spec(method).ok_or_else(invalid)?;
    c.authorize(cap, p)?;
    if p.as_object()
        .ok_or_else(invalid)?
        .keys()
        .any(|k| k != "profile" && !allowed.contains(&k.as_str()))
    {
        return Err(invalid());
    }
    if (method == "groups.list_all" && !c.host_scoped())
        || (!p["connection_id"].is_null() && !c.allows("session:operator"))
    {
        return Err(denied());
    }
    if allowed.contains(&"room_id") {
        text(&p["room_id"])?;
    }
    if p.get("include_disbanded").is_some_and(|v| !v.is_boolean())
        || p.get("include_sessions").is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid());
    }
    if matches!(method, "groups.retry" | "groups.discard" | "groups.approve") {
        text(&p["member_id"])?;
        text(&p["task_id"])?;
        if p["execution_generation"].as_i64().is_none_or(|n| n < 1) {
            return Err(invalid());
        }
        if method == "groups.approve" {
            text(&p["request_id"])?;
            if !matches!(p["choice"].as_str(), Some("once" | "deny")) {
                return Err(invalid());
            }
        }
    }
    if method == "groups.peer.seat" {
        text(&p["connection_id"])?;
        text(&p["member_id"])?;
    }
    if method == "groups.continue" {
        text(&p["discussion_event_id"])?;
    }
    Ok(())
}
fn pagination(p: &Value) -> ControlResult<(i64, i64)> {
    let limit = p
        .get("limit")
        .map_or(Some(MAX_ROOM_LIST_LIMIT as i64), Value::as_i64)
        .ok_or_else(invalid)?;
    let offset = p
        .get("offset")
        .map_or(Some(0), Value::as_i64)
        .ok_or_else(invalid)?;
    if !(1..=MAX_ROOM_LIST_LIMIT as i64).contains(&limit) || offset < 0 {
        return Err(invalid());
    }
    Ok((limit, offset))
}
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
pub struct GroupContext<'a> {
    pub rooms: Rooms<'a>,
    pub profile: &'a str,
    pub gateway_id: &'a str,
    pub owner: Option<&'a HostedOwnerClaim>,
    pub can_access: &'a dyn Fn(&str, &str) -> bool,
    pub running: bool,
}
impl GroupContext<'_> {
    pub fn dispatch_group_control(
        &self,
        c: &AuthorityConnection,
        method: &str,
        p: &Value,
        now: f64,
        service: impl FnOnce(&str, &str, &Value) -> ControlResult,
    ) -> ControlResult {
        validate(c, method, p)?;
        if self.rooms.placement != HostedPlacement::Profile || self.profile != c.profile() {
            return Err(AuthorityRefusal::new("profile_mismatch"));
        }
        let sid = p["room_id"].as_str().unwrap_or_default();
        if !sid.is_empty()
            && !matches!(method, "groups.create" | "groups.peer.invite")
            && !(self.can_access)(c.subject(), sid)
        {
            return Err(denied());
        }
        let disbanded = p["include_disbanded"] == true;
        match method {
            "groups.capabilities" => Ok(
                json!({"protocol_version":PROTOCOL_VERSION,"driver":self.running,
                "persistent_process":true,"authority_gateway_id":self.gateway_id,"max_log_limit":MAX_LOG_LIMIT,
                "features":["room_identity","monotonic_log","replayable_disband","peer_renewal_horizon","saved_machine_link"]}),
            ),
            "groups.list" => {
                let (limit, mut cursor) = pagination(p)?;
                let mut visible = Vec::new();
                let mut next = None;
                'pages: loop {
                    let rows = self
                        .rooms
                        .list_rooms(disbanded, limit, cursor)
                        .map_err(|_| storage())?;
                    let count = rows.len();
                    for row in rows {
                        let id = row
                            .get("room_id")
                            .and_then(Value::as_str)
                            .ok_or_else(storage)?;
                        if (self.can_access)(c.subject(), id) {
                            if visible.len() == limit as usize {
                                next = Some(cursor);
                                break 'pages;
                            }
                            visible.push(row)
                        }
                        cursor = cursor.checked_add(1).ok_or_else(invalid)?;
                    }
                    if count < limit as usize {
                        break;
                    }
                }
                Ok(json!({"rooms":visible,"next_offset":next}))
            }
            "groups.create" => {
                let owner = self
                    .owner
                    .filter(|o| o.actor == c.subject())
                    .ok_or_else(denied)?;
                let room = self
                    .rooms
                    .create_room(
                        sid,
                        text(&p["name"])?,
                        &p["members"],
                        self.gateway_id,
                        Some(owner),
                        now,
                    )
                    .map_err(|_| invalid())?;
                Ok(json!({"room":room}))
            }
            "groups.rename" => Ok(
                json!({"room":self.rooms.rename_room(sid,text(&p["event_id"])?,text(&p["name"])?,now).map_err(|_|invalid())?}),
            ),
            "groups.state" => {
                Ok(json!({"room":self.rooms.room_state(sid,disbanded).map_err(|_|storage())?}))
            }
            "groups.log" => {
                let since = p
                    .get("since_seq")
                    .map_or(Some(0), Value::as_i64)
                    .ok_or_else(invalid)?;
                let limit = p
                    .get("limit")
                    .map_or(Some(MAX_LOG_LIMIT as i64), Value::as_i64)
                    .ok_or_else(invalid)?;
                Ok(Value::Object(
                    self.rooms
                        .read_events(sid, since, limit, disbanded)
                        .map_err(|_| invalid())?,
                ))
            }
            _ => {
                if !self.running && !matches!(method, "profiles.list" | "groups.list_all") {
                    return Err(AuthorityRefusal::new("runtime_coordination_required"));
                }
                let mut supplied = p.clone();
                supplied
                    .as_object_mut()
                    .ok_or_else(invalid)?
                    .remove("profile");
                service(c.subject(), method, &supplied)
            }
        }
    }
}
/// Each supplied page is already filtered for the same authenticated subject.
pub fn list_all_groups(
    c: &AuthorityConnection,
    p: &Value,
    profiles: Vec<(String, ControlResult<Vec<Value>>)>,
) -> ControlResult {
    validate(c, "groups.list_all", p)?;
    let (limit, offset) = pagination(p)?;
    let mut newest: HashMap<String, Value> = HashMap::new();
    let mut unread = Vec::new();
    for (name, page) in profiles {
        let Ok(rows) = page else {
            unread.push(name);
            continue;
        };
        for mut row in rows {
            let id = text(&row["room_id"])?.to_owned();
            let updated = row["updated_at"].as_f64().ok_or_else(invalid)?;
            if newest
                .get(&id)
                .is_none_or(|v| v["updated_at"].as_f64().is_none_or(|u| u < updated))
            {
                row["profile"] = json!(name);
                newest.insert(id, row);
            }
        }
    }
    let mut rows: Vec<_> = newest.into_values().collect();
    rows.sort_by(|a, b| {
        b["updated_at"]
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&a["updated_at"].as_f64().unwrap_or_default())
            .then_with(|| a["room_id"].as_str().cmp(&b["room_id"].as_str()))
    });
    let end = offset.saturating_add(limit);
    let next = (end < rows.len() as i64).then_some(end);
    let page: Vec<_> = rows
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    Ok(json!({"rooms":page,"next_offset":next,"unread_profiles":unread}))
}

pub const ORDERED_ASSET_EXTS: &[&str] = &["png", "jpg", "webp"];

crate::native::inputs::fields! {
    Params {
        choice,
        connection_id,
        discussion_event_id || "",
        event_id,
        execution_generation,
        include_disbanded => false,
        include_sessions => true,
        member_id,
        members,
        name,
        offset => 0,
        payload,
        profile,
        request_id,
        task_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        disbanded_at,
    }
    Status {
        running,
        stopping,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        description || "",
        display_name || "",
        ui_meta,
        ui_meta_revisions ["_ui_meta_revisions"],
    }
    Params {
        room_id,
    }
}

crate::native::inputs::required! {
    Meta {
        ui_meta,
    }
    Params {
        execution_generation,
        request_id,
        room_id,
    }
    Previous {
        updated_at,
    }
    Room {
        room_id,
        updated_at,
    }
    Task {
        identity,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        room_id ["room_id"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Status {
        running_or_stopping ["running", "stopping"],
    }
}

crate::native::inputs::assign! {
    Entry {
        set_description ["description"],
        set_display_name ["display_name"],
        set_ui_meta ["ui_meta"],
        set_ui_meta_revisions ["ui_meta_revisions"],
    }
    Row {
        set_has_avatar ["has_avatar"],
        set_ui_meta ["ui_meta"],
        set_ui_meta_revisions ["ui_meta_revisions"],
    }
}

crate::native::inputs::checks! {
    Params {
        connection_id_is_not_null ["connection_id"] ne => null,
        has_member_id ["member_id"] truthy,
        has_room_id ["room_id"] truthy,
        has_task_id ["task_id"] truthy,
    }
    State {
        disbanded_at_is_null ["disbanded_at"] eq => null,
    }
    Status {
        has_running ["running"] truthy,
        has_stopping ["stopping"] truthy,
    }
}

crate::native::inputs::normalized! {
    Meta {
        description_strip ["description"] trim true true => "",
    }
}
