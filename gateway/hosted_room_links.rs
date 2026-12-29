//! Persist only validated peer routes. Never include grant values in diagnostics.
use super::hosted_rooms_common::{compact_json, exact_fields, identifier};
use crate::persistence::gateway::hosted_rooms::{
    HostedPlacement, HostedRoomPeerRepository, RoomLinkRecord,
};
use serde_json::Value;
pub const MAX_LINKS: i64 = 512;
pub const MAX_GRANT_CHARS: usize = 16384;
use super::hosted_room_peer::{saved_machine_target, stored_room_link_url, GatewayRoomCatalog};
pub struct StoredRoomLink(RoomLinkRecord);
fn status(value: &str) -> Result<&str, String> {
    match value {
        "ready" | "unavailable" | "needs_reauthorization" => Ok(value),
        _ => Err("stored room link status is invalid".into()),
    }
}
impl StoredRoomLink {
    pub fn as_record(&self) -> &RoomLinkRecord {
        &self.0
    }
    pub fn from_mapping(v: &Value) -> Result<Self, String> {
        exact_fields(
            v,
            "stored room link",
            &[
                "room_id",
                "member_id",
                "target_url",
                "target_profile",
                "grant",
                "catalog",
                "cancellation_scope_id",
                "trace_id",
                "updated_at",
            ],
            &["transport_security", "status", "connection_id"],
        )?;
        let short = |key: &str| identifier(&v[key], key, 256, false).map(str::to_owned);
        let (target_url, security) =
            stored_room_link_url(v["target_url"].as_str().ok_or("invalid target_url")?)?;
        let connection_id = saved_machine_target(&target_url)
            .map(|(id, _)| id)
            .unwrap_or_default();
        let transport_security = security.to_owned();
        if v.get("transport_security")
            .is_some_and(|s| s != &transport_security)
        {
            return Err("transport_security does not match target_url".into());
        }
        let grant = v["grant"]
            .as_str()
            .filter(|g| !g.is_empty() && g.chars().count() <= MAX_GRANT_CHARS)
            .ok_or("room grant is missing or too large")?
            .to_owned();
        let updated_at = v["updated_at"]
            .as_f64()
            .filter(|t| *t > 0.0)
            .ok_or("updated_at must be positive")?;
        let state = match v.get("status") {
            None => "ready",
            Some(s) => status(s.as_str().unwrap_or_default())?,
        };
        Ok(Self(RoomLinkRecord {
            room_id: short("room_id")?,
            member_id: short("member_id")?,
            target_profile: short("target_profile")?,
            target_url,
            transport_security,
            connection_id,
            grant,
            updated_at,
            status: state.into(),
            trace_id: short("trace_id")?,
            cancellation_scope_id: short("cancellation_scope_id")?,
            catalog_json: compact_json(
                GatewayRoomCatalog::from_mapping(&v["catalog"])?.as_mapping(),
                false,
            ),
        }))
    }
    pub fn from_record(mut row: Value) -> Result<Self, String> {
        let data = row.as_object_mut().ok_or("invalid record")?;
        let raw = data.remove("catalog_json").ok_or("missing catalog")?;
        data.insert(
            "catalog".into(),
            serde_json::from_str(raw.as_str().ok_or("invalid catalog")?)
                .map_err(|_| "stored room link catalog is unreadable")?,
        );
        Self::from_mapping(&row)
    }
}
pub fn load_room_links_tolerant(
    store: &impl HostedRoomPeerRepository,
    placement: HostedPlacement,
) -> Result<(Vec<StoredRoomLink>, Vec<String>), String> {
    let rows = store
        .list_room_link_records(placement)
        .map_err(|e| e.to_string())?;
    let mut links = vec![];
    let mut errors = vec![];
    for row in rows {
        let invalid = format!(
            "{}:{}:invalid",
            row.get("room_id")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
            row.get("member_id")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        );
        match StoredRoomLink::from_record(Value::Object(row)) {
            Ok(link) => links.push(link),
            Err(_) => errors.push(invalid),
        }
    }
    Ok((links, errors))
}
pub fn load_room_links(
    store: &impl HostedRoomPeerRepository,
    placement: HostedPlacement,
) -> Result<Vec<StoredRoomLink>, String> {
    let (links, errors) = load_room_links_tolerant(store, placement)?;
    if errors.is_empty() {
        Ok(links)
    } else {
        Err(errors.join(", "))
    }
}
pub fn save_room_link(
    store: &impl HostedRoomPeerRepository,
    placement: HostedPlacement,
    link: &StoredRoomLink,
    repin_member: bool,
) -> Result<(), String> {
    store
        .upsert_room_link_record(placement, link.as_record(), MAX_LINKS, true, repin_member)
        .map_err(|e| e.to_string())
}
pub fn mark_room_link_status(
    store: &impl HostedRoomPeerRepository,
    placement: HostedPlacement,
    room: &str,
    member: &str,
    state: &str,
    now: Option<f64>,
) -> Result<bool, String> {
    let room = identifier(&Value::from(room), "room_id", 256, false)?.to_owned();
    let member = identifier(&Value::from(member), "member_id", 256, false)?.to_owned();
    store
        .update_room_link_status(placement, &room, &member, status(state)?, now)
        .map_err(|e| e.to_string())
}
