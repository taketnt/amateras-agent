//! Explicit local handoff. The profile import commits before the source receipt.
use super::hosted_rooms::{
    clock, id, local_authority_gateway_id, HostedStore, MAX_ROOM_LIST_LIMIT,
};
use crate::persistence::{
    gateway::hosted_rooms::*, sqlite::gateway::_hosted_rooms_common::invalid,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
pub const SOURCE_NAME: &str = "shared-state.db";
pub fn source_for(target: &Path) -> Option<PathBuf> {
    if target.file_name()?.to_str()? != "state.db" {
        return None;
    }
    let source = target.with_file_name(SOURCE_NAME);
    source.symlink_metadata().ok()?.is_file().then_some(source)
}
pub fn handoff_gateway_id(install: &str) -> RoomResult<String> {
    id(
        &format!("{}:gateway-store", local_authority_gateway_id(install)?),
        "handoff_gateway_id",
    )
}
pub fn handed_room_ids(store: &HostedStore, install: &str) -> RoomResult<BTreeSet<String>> {
    store.handed_room_ids(&handoff_gateway_id(install)?)
}
pub fn import_standalone_rooms(
    store: &HostedStore,
    install: &str,
    owner: &str,
    epoch: i64,
    now: f64,
) -> RoomResult<i64> {
    let Some(source) = source_for(&store.profile) else {
        return Ok(0);
    };
    if source != store.shared
        || epoch <= 0
        || owner.trim().is_empty()
        || !store.profile.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err(invalid("invalid hosted room handoff scope"));
    }
    let local = local_authority_gateway_id(install)?;
    let handoff = handoff_gateway_id(install)?;
    let stamp = clock(now)?;
    let mut offset = 0;
    let mut pending = Vec::new();
    loop {
        let rows = store.list_rooms(
            HostedPlacement::Shared,
            false,
            MAX_ROOM_LIST_LIMIT as i64,
            offset,
        )?;
        for row in &rows {
            if row.get("authority_gateway_id").and_then(|v| v.as_str()) == Some(local.as_str()) {
                let room = row
                    .get("room_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| invalid("missing room"))?;
                let next = row
                    .get("authority_epoch")
                    .and_then(|v| v.as_i64())
                    .filter(|n| *n > 0)
                    .and_then(|v| v.checked_add(1))
                    .ok_or_else(|| invalid("invalid epoch"))?;
                pending.push((id(room, "room_id")?, next));
            }
        }
        if rows.len() < MAX_ROOM_LIST_LIMIT {
            break;
        }
        offset += rows.len() as i64;
    }
    for (room, next) in pending {
        store.demote_room(
            HostedPlacement::Shared,
            &room,
            &handoff,
            next,
            &local,
            stamp,
        )?;
    }
    let fenced: Vec<_> = store.fenced_room_ids(&handoff)?.into_iter().collect();
    if fenced.is_empty() {
        return Ok(0);
    }
    let copied = store.import_fenced_rooms(Some(epoch), &fenced, owner, &local, &handoff, stamp)?;
    store.record_room_handoff(&fenced, stamp)?;
    Ok(copied)
}
