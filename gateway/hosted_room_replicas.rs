//! Validate incoming room pages before touching the local replica.
use crate::{
    persistence::gateway::hosted_rooms::{
        HostedPlacement, HostedRoomReplicaRepository, Object, ReplicaPage,
    },
    session_rules::hosted_rooms as rules,
};
use serde_json::Value;
fn room(value: &Value) -> Result<String, String> {
    rules::identifier(value, "room_id", rules::MAX_ROOM_ID_CHARS)
}
fn gateway(value: &Value, label: &str) -> Result<String, String> {
    rules::identifier(value, label, rules::MAX_ACTOR_ID_CHARS)
}
pub fn ingest_page(
    store: &impl HostedRoomReplicaRepository,
    placement: HostedPlacement,
    id: &Value,
    name: &Value,
    members: &Value,
    page: &Value,
    now: Option<f64>,
) -> Result<Object, String> {
    let id = room(id)?;
    let name = name
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= rules::MAX_ROOM_NAME_CHARS)
        .ok_or("invalid room name")?;
    let (_, encoded) = rules::validate_members(members)?;
    let (events, authority) = rules::validate_page(page)?;
    let replica = ReplicaPage {
        authority_gateway_id: authority["gateway_id"]
            .as_str()
            .ok_or("invalid gateway_id")?
            .into(),
        authority_epoch: authority["epoch"].as_i64().ok_or("invalid epoch")?,
        events: events
            .iter()
            .map(|e| e.as_object().cloned().ok_or("invalid event"))
            .collect::<Result<_, _>>()?,
        latest_seq: page["latest_seq"].as_i64(),
    };
    store
        .ingest_page(placement, &id, name, &encoded, &replica, now)
        .map_err(|e| e.to_string())
}
pub fn replica_state(
    store: &impl HostedRoomReplicaRepository,
    placement: HostedPlacement,
    id: &Value,
) -> Result<Object, String> {
    store
        .replica_state(placement, &room(id)?)
        .map_err(|e| e.to_string())
}
pub fn promote_replica(
    store: &impl HostedRoomReplicaRepository,
    placement: HostedPlacement,
    id: &Value,
    local: &Value,
    reason: &str,
    now: Option<f64>,
) -> Result<Object, String> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > 200 {
        return Err("reason must be a non-empty string of at most 200 chars".into());
    }
    store
        .promote_replica(
            placement,
            &room(id)?,
            &gateway(local, "local_gateway_id")?,
            reason,
            now,
        )
        .map_err(|e| e.to_string())
}
pub fn demote_room(
    store: &impl HostedRoomReplicaRepository,
    placement: HostedPlacement,
    id: &Value,
    observed: &Value,
    epoch: i64,
    local: &Value,
    now: Option<f64>,
) -> Result<Object, String> {
    if epoch < 1 {
        return Err("observed_epoch must be a positive integer".into());
    }
    store
        .demote_room(
            placement,
            &room(id)?,
            &gateway(observed, "observed_gateway_id")?,
            epoch,
            &gateway(local, "local_gateway_id")?,
            now,
        )
        .map_err(|e| e.to_string())
}
