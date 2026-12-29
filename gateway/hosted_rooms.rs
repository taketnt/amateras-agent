//! Gateway validation over the local hosted-room repository.
pub use crate::persistence::sqlite::gateway::_hosted_store::HostedStore;
use crate::persistence::{
    gateway::hosted_rooms::*, sqlite::gateway::_hosted_rooms_common::invalid,
};
use crate::session_rules::hosted_rooms as rules;
pub use crate::session_rules::hosted_rooms::{
    user_event_id, MAX_LOG_LIMIT, MAX_ROOM_LIST_LIMIT, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) fn id(value: &str, label: &str) -> RoomResult<String> {
    rules::identifier(&json!(value), label, 128).map_err(invalid)
}
pub(super) fn clock(now: f64) -> RoomResult<Option<f64>> {
    if !now.is_finite() {
        return Err(invalid("invalid timestamp"));
    }
    Ok(Some(now))
}
fn name(value: &str) -> RoomResult<&str> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > rules::MAX_ROOM_NAME_CHARS {
        return Err(invalid("invalid room name"));
    }
    Ok(value)
}
pub fn local_authority_gateway_id(install: &str) -> RoomResult<String> {
    if install.trim().is_empty() {
        return Err(invalid("missing installation identity"));
    }
    id(&format!("install:{install}"), "authority_gateway_id")
}
pub struct Rooms<'a> {
    pub store: &'a HostedStore,
    pub placement: HostedPlacement,
}
impl Rooms<'_> {
    pub fn create_room(
        &self,
        room: &str,
        title: &str,
        members: &Value,
        gateway: &str,
        owner: Option<&HostedOwnerClaim>,
        now: f64,
    ) -> RoomResult<Object> {
        let (values, _) = rules::validate_members(members).map_err(invalid)?;
        let members = values
            .iter()
            .map(|v| {
                v.as_object()
                    .cloned()
                    .ok_or_else(|| invalid("invalid member"))
            })
            .collect::<RoomResult<Vec<_>>>()?;
        self.store.create_room(CreateRoomRequest {
            placement: self.placement,
            room_id: &id(room, "room_id")?,
            name: name(title)?,
            members: &members,
            authority_gateway_id: &id(gateway, "authority_gateway_id")?,
            owner,
            now: clock(now)?,
        })
    }
    pub fn list_rooms(
        &self,
        include_disbanded: bool,
        limit: i64,
        offset: i64,
    ) -> RoomResult<Vec<Object>> {
        if !(1..=MAX_ROOM_LIST_LIMIT as i64).contains(&limit) || offset < 0 {
            return Err(invalid("invalid room pagination"));
        }
        self.store
            .list_rooms(self.placement, include_disbanded, limit, offset)
    }
    pub fn rename_room(
        &self,
        room: &str,
        event: &str,
        title: &str,
        now: f64,
    ) -> RoomResult<Object> {
        self.store.rename_room(
            self.placement,
            &id(room, "room_id")?,
            &id(event, "event_id")?,
            name(title)?,
            clock(now)?,
        )
    }
    pub fn room_state(&self, room: &str, include_disbanded: bool) -> RoomResult<Object> {
        self.store
            .room_state(self.placement, &id(room, "room_id")?, include_disbanded)
    }
    pub fn read_events(
        &self,
        room: &str,
        since: i64,
        limit: i64,
        include_disbanded: bool,
    ) -> RoomResult<Object> {
        if since < 0 || !(1..=MAX_LOG_LIMIT as i64).contains(&limit) {
            return Err(invalid("invalid event pagination"));
        }
        self.store.read_events(
            self.placement,
            &id(room, "room_id")?,
            since,
            limit,
            include_disbanded,
        )
    }
    #[allow(clippy::too_many_arguments)] // Keep the upstream call signature.
    pub fn append_event(
        &self,
        room: &str,
        event: &str,
        kind: &str,
        actor: &Value,
        payload: &Value,
        gateway: &str,
        epoch: i64,
        latest: Option<i64>,
        control_reserve: bool,
        now: f64,
    ) -> RoomResult<Object> {
        if latest.is_some_and(|s| s < 0) || epoch <= 0 || kind.len() > rules::MAX_EVENT_KIND_CHARS {
            return Err(invalid("invalid event fence"));
        }
        let gateway = id(gateway, "authority_gateway_id")?;
        let (actor, _) = rules::validate_actor(actor, kind).map_err(invalid)?;
        if actor["kind"] == "gateway" && actor["id"] != gateway.as_str() {
            return Err(invalid("gateway actor mismatch"));
        }
        let actor: BTreeMap<String, String> =
            serde_json::from_value(actor).map_err(|_| invalid("invalid actor"))?;
        rules::canonical_json(payload, "payload", rules::MAX_EVENT_JSON_BYTES, false)
            .map_err(invalid)?;
        let payload = payload
            .as_object()
            .ok_or_else(|| invalid("invalid payload"))?;
        self.store.append_event(AppendEventRequest {
            placement: self.placement,
            room_id: &id(room, "room_id")?,
            event_id: &id(event, "event_id")?,
            kind,
            actor: &actor,
            payload,
            authority_gateway_id: &gateway,
            authority_epoch: epoch,
            expected_latest_seq: latest,
            control_reserve,
            now: clock(now)?,
        })
    }
    pub fn request_room_stop(
        &self,
        room: &str,
        cancel: &str,
        gateway: &str,
        epoch: i64,
        now: f64,
    ) -> RoomResult<Object> {
        let cancel = id(cancel, "cancel_id")?;
        let hash = format!("{:x}", Sha256::digest(cancel.as_bytes()));
        self.append_event(
            room,
            &format!("room-stop:{}", &hash[..32]),
            "room.stop_requested",
            &json!({"kind":"gateway","id":gateway}),
            &json!({"cancel_id":cancel}),
            gateway,
            epoch,
            None,
            false,
            now,
        )
    }
    pub fn claim_authority(
        &self,
        room: &str,
        expected: &str,
        epoch: i64,
        new: &str,
        event: &str,
        now: f64,
    ) -> RoomResult<Object> {
        if epoch <= 0 {
            return Err(invalid("invalid authority epoch"));
        }
        self.store.claim_authority(ClaimAuthorityRequest {
            placement: self.placement,
            room_id: &id(room, "room_id")?,
            expected_gateway_id: &id(expected, "expected_gateway_id")?,
            expected_epoch: epoch,
            new_gateway_id: &id(new, "new_gateway_id")?,
            event_id: &id(event, "event_id")?,
            now: clock(now)?,
        })
    }
    pub fn disband_room(
        &self,
        room: &str,
        gateway: &str,
        epoch: i64,
        now: f64,
    ) -> RoomResult<Object> {
        if epoch <= 0 {
            return Err(invalid("invalid authority epoch"));
        }
        self.store.disband_room(
            self.placement,
            &id(room, "room_id")?,
            &id(gateway, "gateway_id")?,
            epoch,
            clock(now)?,
        )
    }
    pub fn prune_disbanded_rooms(&self, now: f64) -> RoomResult<i64> {
        self.store
            .prune_disbanded_rooms(self.placement, clock(now)?)
    }
}
