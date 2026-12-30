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

impl<'a> super::hosted_rooms::Rooms<'a> {
    pub fn policy_checkpoint(&self) -> RoomResult<HostedRoomPolicyCheckpoint<'a>> {
        HostedRoomPolicyCheckpoint::new(self.store, self.placement, MAX_ACTIVE_POLICY_EVENTS)
    }
}

#[test]
fn sqlite_checkpoint_replays_room_and_enforces_cursor() {
    use super::hosted_rooms::{HostedStore, Rooms};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "aa-policy-{}-{}-{}",
        std::process::id(),
        crate::cron::jobs_time::now_epoch(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let store = HostedStore::new(&root.join("profile.db"), &root);
    let placement = HostedPlacement::Shared;
    let rooms = Rooms {
        store: &store,
        placement,
    };
    assert!(HostedRoomPolicyCheckpoint::new(&store, placement, 0).is_err());
    rooms
        .create_room("r", "room", &json!([]), "g", None, 1.)
        .unwrap();
    let checkpoint = rooms.policy_checkpoint().unwrap();
    assert_eq!(checkpoint.sync("r", 0).unwrap(), 0);
    assert!(checkpoint.sync("r", 1).is_err());
    rooms
        .append_event(
            "r",
            "e",
            "message.user",
            &json!({"kind":"user","id":"u"}),
            &json!({"thread_id":"t","text":"hello"}),
            "g",
            1,
            Some(0),
            false,
            2.,
        )
        .unwrap();
    assert_eq!(checkpoint.sync("r", 1).unwrap(), 1);
    assert_eq!(checkpoint.snapshot("r", 1).unwrap().events.len(), 1);
    assert_eq!(
        checkpoint
            .events_for_task("r", 1, None, None)
            .unwrap()
            .len(),
        1
    );
    assert!(!checkpoint
        .publication_exists("r", "task", "settled", 1)
        .unwrap());
    checkpoint.compact_completed("r").unwrap();
    assert_eq!(checkpoint.sync("r", 1).unwrap(), 1);
    std::fs::remove_dir_all(root).unwrap();
}
