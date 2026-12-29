use crate::persistence::gateway::hosted_rooms::{
    AppendEventRequest, HostedPlacement, HostedRoomError, HostedRoomRepository, Object,
    RoomErrorKind, RoomResult, SaveRoomSettingsRequest,
};
use crate::session_rules::hosted_rooms::{
    context_from_payload, identifier, MAX_ACTOR_ID_CHARS, MAX_ACTOR_LABEL_CHARS,
};
pub use crate::session_rules::hosted_rooms::{
    validate_context, CONTEXT_EVENT_KIND, MAX_NOTES_BYTES, MAX_PURPOSE_CHARS, ROUTING_MODES,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub const SCHEDULED_POST_PREFIX: &str = "cron:";
pub const SCHEDULED_NOTICE_PREFIX: &str = "cron-notice:";
const MAX_USER_TEXT_BYTES: usize = 64 * 1024;
fn invalid(message: String) -> HostedRoomError {
    HostedRoomError::Room {
        kind: RoomErrorKind::HostedRoomRefusal,
        message,
    }
}
fn id(raw: &str, label: &str) -> RoomResult<String> {
    identifier(&json!(raw), label, 128).map_err(invalid)
}
pub fn scheduled_post_kind(actor: &Value) -> Option<&'static str> {
    if actor["kind"] != "user" {
        return None;
    }
    let name = actor["id"].as_str()?;
    if name.starts_with(SCHEDULED_NOTICE_PREFIX) {
        Some("notice")
    } else if name.starts_with(SCHEDULED_POST_PREFIX) {
        Some("post")
    } else {
        None
    }
}
pub struct RoomContext<'a> {
    pub store: &'a dyn HostedRoomRepository,
    pub placement: HostedPlacement,
    pub local_gateway_id: &'a str,
}
impl RoomContext<'_> {
    fn local_authority(&self, room_id: &str) -> RoomResult<(Value, i64)> {
        let state = Value::Object(self.store.room_state(self.placement, room_id, false)?);
        if state["authority_gateway_id"] != self.local_gateway_id
            || self.local_gateway_id.is_empty()
        {
            return Err(HostedRoomError::Room {
                kind: RoomErrorKind::AuthorityConflictError,
                message: "Room belongs to another gateway".into(),
            });
        }
        let epoch = state["authority_epoch"]
            .as_i64()
            .filter(|e| *e > 0)
            .ok_or_else(|| invalid("invalid authority epoch".into()))?;
        Ok((state, epoch))
    }
    pub fn room_context(&self, room_id: &str, before_seq: Option<i64>) -> RoomResult<Value> {
        let payload = self.store.latest_event_payload(
            self.placement,
            &id(room_id, "room_id")?,
            CONTEXT_EVENT_KIND,
            before_seq,
        )?;
        Ok(context_from_payload(
            &payload.map(Value::Object).unwrap_or(Value::Null),
        ))
    }
    pub fn groups_state_result(
        &self,
        room: &Value,
        driver_status: Option<Value>,
    ) -> RoomResult<Value> {
        let mut result = json!({"room":room,"change_events":true});
        if room["disbanded_at"].is_null() {
            result["context"] = self.room_context(room["room_id"].as_str().unwrap_or(""), None)?;
            if let Some(status) = driver_status {
                result["driver_status"] = status;
            }
        }
        Ok(result)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn set_room_context(
        &self,
        room_id: &str,
        event_id: &str,
        purpose: &str,
        notes: &str,
        routing: Option<&str>,
        lead: Option<&str>,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        let room = id(room_id, "room_id")?;
        let (state, epoch) = self.local_authority(&room)?;
        let seated: Vec<_> = state["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["member_id"].as_str().map(str::to_string))
            .collect();
        self.store.save_room_settings(SaveRoomSettingsRequest {
            placement: self.placement,
            room_id: &room,
            event_id: &id(event_id, "event_id")?,
            purpose,
            notes,
            routing,
            lead_member_id: lead,
            seated_member_ids: &seated,
            authority_gateway_id: self.local_gateway_id,
            authority_epoch: epoch,
            now,
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn post_scheduled_message(
        &self,
        room_id: &str,
        job_id: &str,
        job_name: &str,
        run_key: &str,
        text: &str,
        notice: bool,
        now: Option<f64>,
    ) -> RoomResult<Object> {
        let room = id(room_id, "room_id")?;
        let (_, epoch) = self.local_authority(&room)?;
        let key = [
            room.as_str(),
            job_id,
            run_key,
            if notice { "True" } else { "False" },
        ]
        .join("\0");
        let hash = format!("{:x}", Sha256::digest(key.as_bytes()));
        let event_id = format!("cron-post:{}", &hash[..40]);
        let mut content = text.to_owned();
        if content.len() > MAX_USER_TEXT_BYTES {
            let suffix = "\n\n[Output truncated to fit the room.]";
            let mut cut = MAX_USER_TEXT_BYTES - suffix.len();
            while !content.is_char_boundary(cut) {
                cut -= 1;
            }
            content.truncate(cut);
            content.push_str(suffix);
        }
        if content.trim().is_empty() {
            return Err(invalid("scheduled message cannot be empty".into()));
        }
        let payload = Object::from_iter([
            (
                "thread_id".to_string(),
                json!(format!("cron-{}", &hash[..24])),
            ),
            ("text".to_string(), json!(content.trim())),
        ]);
        let prefix = if notice {
            SCHEDULED_NOTICE_PREFIX
        } else {
            SCHEDULED_POST_PREFIX
        };
        let label: String = job_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._:-".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .take(MAX_ACTOR_ID_CHARS - prefix.len())
            .collect();
        let display = if job_name.is_empty() {
            job_id
        } else {
            job_name
        };
        let actor = BTreeMap::from([
            ("kind".to_string(), "user".to_string()),
            (
                "id".to_string(),
                format!("{prefix}{}", if label.is_empty() { "job" } else { &label }),
            ),
            (
                "display_name".to_string(),
                display.chars().take(MAX_ACTOR_LABEL_CHARS).collect(),
            ),
        ]);
        let result = self.store.append_event(AppendEventRequest {
            placement: self.placement,
            room_id: &room,
            event_id: &event_id,
            kind: "message.user",
            actor: &actor,
            payload: &payload,
            authority_gateway_id: self.local_gateway_id,
            authority_epoch: epoch,
            expected_latest_seq: None,
            control_reserve: false,
            now,
        });
        match result {
            Err(
                err @ HostedRoomError::Room {
                    kind: RoomErrorKind::EventConflictError,
                    ..
                },
            ) => {
                let mut saved = self
                    .store
                    .event_by_id(self.placement, &room, &event_id)?
                    .ok_or(err)?;
                saved.insert("idempotent".into(), json!(true));
                Ok(saved)
            }
            other => other,
        }
    }
}
