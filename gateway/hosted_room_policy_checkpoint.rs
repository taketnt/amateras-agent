use super::hosted_room_task_input::validate_task_input;
use crate::persistence::gateway::hosted_rooms::{
    HostedPlacement, HostedRoomError, HostedRoomPolicyRepository, Object, PolicySnapshot,
    RoomErrorKind, RoomResult,
};
use serde_json::Value;
pub const MAX_ACTIVE_POLICY_EVENTS: i64 = 64;
pub struct HostedRoomPolicyCheckpoint<'a> {
    store: &'a dyn HostedRoomPolicyRepository,
    placement: HostedPlacement,
    max_active_events: i64,
}
fn invalid(message: String) -> HostedRoomError {
    HostedRoomError::Room {
        kind: RoomErrorKind::PolicyProjectionError,
        message,
    }
}
impl<'a> HostedRoomPolicyCheckpoint<'a> {
    pub fn new(
        store: &'a dyn HostedRoomPolicyRepository,
        placement: HostedPlacement,
        max_active_events: i64,
    ) -> RoomResult<Self> {
        if max_active_events < 1 {
            return Err(invalid(
                "max_active_events must be a positive integer".into(),
            ));
        }
        Ok(Self {
            store,
            placement,
            max_active_events,
        })
    }
    pub fn snapshot(&self, room_id: &str, latest_seq: i64) -> RoomResult<PolicySnapshot> {
        self.store
            .snapshot(self.placement, room_id, latest_seq, self.max_active_events)
    }
    pub fn sync(&self, room_id: &str, latest_seq: i64) -> RoomResult<i64> {
        Ok(self.snapshot(room_id, latest_seq)?.through_seq)
    }
    pub fn publication_exists(
        &self,
        room_id: &str,
        task_id: &str,
        status: &str,
        generation: i64,
    ) -> RoomResult<bool> {
        self.store.publication_exists(
            self.placement,
            room_id,
            task_id,
            status,
            generation,
            self.max_active_events,
        )
    }
    pub fn events_for_task(
        &self,
        room_id: &str,
        source_event_seq: i64,
        input_context: Option<&Object>,
        task_id: Option<&str>,
    ) -> RoomResult<Vec<Object>> {
        if let Some(ctx) = input_context {
            validate_task_input(&Value::Object(ctx.clone())).map_err(invalid)?;
        }
        self.store.events_for_task(
            self.placement,
            room_id,
            source_event_seq,
            input_context,
            task_id,
            self.max_active_events,
        )
    }
    pub fn compact_completed(&self, room_id: &str) -> RoomResult<()> {
        self.store
            .compact_completed(self.placement, room_id, self.max_active_events)
    }
}
