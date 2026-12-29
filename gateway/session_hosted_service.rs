//! Profile-scoped hosted rooms. The runtime supplies verified identity and epoch.
use super::{
    hosted_room_attachments::HostedRoomAttachmentStore,
    hosted_rooms::{id, Rooms},
    session_contract::{AuthorityRefusal, SessionActor},
    session_controls::{denied, fields, invalid, text, ControlResult},
    session_hosted_members::MemberRoster,
    session_hosted_transport::{source_attachment_chunk, source_attachment_digests},
};
use crate::persistence::{authority::vocabulary::OwnerRule, gateway::hosted_rooms::*};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(super) fn fault(e: HostedRoomError) -> AuthorityRefusal {
    AuthorityRefusal::new(e.reason().unwrap_or("storage_unavailable"))
}
pub fn attempt_retired(task: &Value, generation: i64) -> bool {
    task["execution_generation"].as_i64().is_some_and(|n| {
        n > generation
            || n == generation
                && matches!(
                    task["status"].as_str(),
                    Some(
                        "queued"
                            | "deferred"
                            | "settled"
                            | "failed"
                            | "cancelled"
                            | "indeterminate"
                    )
                )
    })
}
pub fn stale_hosted_task() -> AuthorityRefusal {
    AuthorityRefusal::with_context(
        "stale_hosted_task",
        Some("task"),
        Some("the room no longer holds this attempt"),
    )
}
pub fn task_member_id(t: &Value) -> ControlResult<&str> {
    let p = &t["payload"];
    text(p.get("target_member_id").unwrap_or(&p["target_profile"]))
}
pub struct CanonicalHostedRoomService<'a> {
    pub rooms: Rooms<'a>,
    pub profile_id: &'a str,
    pub gateway: &'a str,
    pub epoch: i64,
    pub rule: Option<OwnerRule>,
    pub roster: MemberRoster,
}
impl CanonicalHostedRoomService<'_> {
    pub fn attachments(&self) -> HostedRoomAttachmentStore<'_> {
        HostedRoomAttachmentStore {
            repository: self.rooms.store,
            placement: self.rooms.placement,
            clock: None,
        }
    }
    pub fn probe_native_room_owner(&self, room: &str) -> ControlResult<bool> {
        self.rooms.store.probe_room_owner(room).map_err(fault)
    }
    fn check(&self, actor: &SessionActor, room: &str, cap: &str) -> ControlResult<()> {
        if self.rooms.placement != HostedPlacement::Profile
            || self.profile_id != actor.profile_id
            || actor.subject.trim().is_empty()
            || !actor.capabilities.contains(cap)
        {
            return Err(denied());
        }
        id(room, "room_id").map_err(|_| invalid())?;
        Ok(())
    }
    pub fn authorize_room(&self, actor: &SessionActor, room: &str, cap: &str) -> ControlResult {
        self.check(actor, room, cap)?;
        self.rooms
            .store
            .claim_owner(self.epoch, room, &actor.subject, self.rule.as_ref())
            .map_err(fault)?;
        self.owned(room)
    }
    pub fn owned(&self, room: &str) -> ControlResult {
        let state = Value::Object(self.rooms.room_state(room, false).map_err(fault)?);
        if self.rooms.placement != HostedPlacement::Profile
            || state["authority_gateway_id"] != self.gateway
            || state["authority_epoch"].as_i64().is_none()
        {
            return Err(denied());
        }
        Ok(state)
    }
    pub fn create_room(
        &self,
        actor: &SessionActor,
        room: &str,
        name: &str,
        members: &Value,
        now: f64,
    ) -> ControlResult {
        self.check(actor, room, "session:create")?;
        self.roster.refuse_unseatable(members)?;
        let profiles: Vec<_> = self.roster.homes.keys().cloned().collect();
        let normalized = super::hosted_room_discussion::validate_roster(members, &profiles)
            .map_err(|_| invalid())?;
        let seats: Vec<_> = normalized
            .into_iter()
            .enumerate()
            .map(|(i, m)| {
                let mut seat = json!({"member_id":m.member_id,"profile":m.profile,"handle":m.handle,
                "target":members[i].get("target").cloned().unwrap_or_else(||json!({}))});
                if !m.display_name.is_empty() {
                    seat["display_name"] = json!(m.display_name)
                }
                seat
            })
            .collect();
        let owner = HostedOwnerClaim {
            epoch: self.epoch,
            actor: actor.subject.clone(),
            rule: self.rule.clone(),
        };
        self.rooms
            .create_room(
                room,
                name,
                &Value::Array(seats),
                self.gateway,
                Some(&owner),
                now,
            )
            .map(Value::Object)
            .map_err(fault)
    }
    pub fn attest(&self, selector: &Value, op: &str, p: &Value) -> ControlResult {
        fields(selector, &["room_id", "member_id", "profile"])?;
        let room = text(&selector["room_id"])?;
        let member = text(&selector["member_id"])?;
        let profile = text(&selector["profile"])?;
        let owner = self
            .rooms
            .store
            .owner(room)
            .map_err(fault)?
            .filter(|s| !s.is_empty())
            .ok_or_else(denied)?;
        let state = self.owned(room)?;
        if !state["members"].as_array().into_iter().flatten().any(|m| {
            m["member_id"] == member
                && m["profile"] == profile
                && m["target"].get("kind").is_none_or(|v| v == "local")
        }) {
            return Err(denied());
        }
        let home = text(&p["_target_home"])?;
        if self
            .roster
            .homes
            .get(profile)
            .and_then(|path| path.to_str())
            != Some(home)
        {
            if !matches!(
                op,
                "resolve_exact"
                    | "resume"
                    | "info"
                    | "interrupt"
                    | "history"
                    | "results"
                    | "discard"
            ) || !self
                .rooms
                .store
                .stopping_attempt_homes(room, member)
                .map_err(fault)?
                .iter()
                .any(|s| s == home)
            {
                return Err(denied());
            }
            if let Some(expected) = p.get("expected_task_id") {
                let t = Value::Object(
                    self.rooms
                        .task_by_id(room, text(expected)?)
                        .map_err(fault)?
                        .ok_or_else(denied)?,
                );
                if task_member_id(&t)? != member
                    || super::session_hosted_member_homes::stopping_attempt_home(
                        self.rooms.store,
                        room,
                        member,
                        &t,
                    )
                    .map_err(fault)?
                    .as_deref()
                        != Some(home)
                {
                    return Err(denied());
                }
            }
        }
        let mut out = json!({"owner":owner,"target_home":home});
        if matches!(op, "submit" | "execute" | "attachment") {
            let task = text(&p["task"]["task_id"])?;
            let generation = p["execution_generation"]
                .as_i64()
                .filter(|v| *v > 0)
                .ok_or_else(invalid)?;
            let t = Value::Object(
                self.rooms
                    .task_by_id(room, task)
                    .map_err(fault)?
                    .ok_or_else(stale_hosted_task)?,
            );
            if t["identity"] != p["task"]
                || t["identity"]["room_id"] != room
                || task_member_id(&t)? != member
                || t["payload"]["target_profile"] != profile
            {
                return Err(denied());
            }
            let prompt = text(&t["payload"]["prompt"])?;
            let manifest = t["payload"]
                .get("attachments")
                .cloned()
                .unwrap_or_else(|| json!([]));
            if op == "execute" && attempt_retired(&t, generation) {
                out["retired"] = json!(true)
            } else if t["status"] != "running" || t["execution_generation"] != generation {
                return Err(denied());
            }
            if op != "execute" {
                let matches = if let Some(h) = p.get("prompt_sha256") {
                    h == &json!(format!("{:x}", Sha256::digest(prompt.as_bytes())))
                } else {
                    p["prompt"] == prompt
                };
                if !matches
                    || p.get("attachments")
                        .filter(|a| !a.is_null())
                        .cloned()
                        .unwrap_or_else(|| json!([]))
                        != manifest
                {
                    return Err(denied());
                }
            }
            if op == "submit" {
                self.rooms
                    .store
                    .record_attempt_home(room, member, task, generation, home)
                    .map_err(fault)?;
            }
            if op == "attachment" {
                let chunk =
                    source_attachment_chunk(&self.attachments(), member, room, &manifest, p)?;
                out.as_object_mut()
                    .ok_or_else(invalid)?
                    .extend(chunk.as_object().ok_or_else(invalid)?.clone());
            } else {
                out["prompt"] = json!(prompt);
                out["attachment_digests"] =
                    source_attachment_digests(&self.attachments(), member, room, &manifest)?;
                out["attachments"] = manifest;
            }
        } else if !super::session_hosted_transport::OPERATIONS.contains(&op) {
            return Err(invalid());
        }
        Ok(out)
    }
}
