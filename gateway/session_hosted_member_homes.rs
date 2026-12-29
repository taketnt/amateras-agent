//! Persist the actual home before handoff. A failed probe never proves a stop.
use super::session_contract::{AuthorityRefusal, SessionResult};
use crate::persistence::gateway::hosted_rooms::{HostedRoomRepository, RoomResult};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
pub fn record_member_home(
    repo: &impl HostedRoomRepository,
    room: &str,
    member: &str,
    home: &str,
) -> RoomResult<()> {
    if repo.member_homes(room, member)?.iter().any(|h| h == home) {
        return Ok(());
    }
    repo.record_member_home(room, member, home)
}
pub fn record_attempt_home(
    repo: &impl HostedRoomRepository,
    room: &str,
    member: &str,
    task: &str,
    generation: i64,
    home: &str,
) -> RoomResult<()> {
    repo.record_attempt_home(room, member, task, generation, home)
}
pub fn stopping_attempt_home(
    repo: &impl HostedRoomRepository,
    room: &str,
    member: &str,
    task: &Value,
) -> RoomResult<Option<String>> {
    if !matches!(task["status"].as_str(), Some("stopping" | "deferred")) {
        return Ok(None);
    }
    repo.attempt_home(
        room,
        member,
        task["identity"]["task_id"].as_str().unwrap_or_default(),
        task["execution_generation"].as_i64().unwrap_or(-1),
    )
}
pub fn stopping_attempt_homes(
    repo: &impl HostedRoomRepository,
    room: &str,
    member: &str,
) -> RoomResult<BTreeSet<String>> {
    Ok(repo
        .stopping_attempt_homes(room, member)?
        .into_iter()
        .collect())
}
pub struct StopHomes {
    pub profile: String,
    pub served: Option<PathBuf>,
    pub recorded: BTreeSet<PathBuf>,
    pub admitted: Option<PathBuf>,
}
impl StopHomes {
    pub fn load(
        repo: &impl HostedRoomRepository,
        room: &str,
        member: &str,
        task: &Value,
        served: Option<PathBuf>,
    ) -> RoomResult<Self> {
        Ok(Self {
            profile: task["payload"]["target_profile"]
                .as_str()
                .unwrap_or_default()
                .into(),
            served,
            recorded: repo
                .member_homes(room, member)?
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            admitted: stopping_attempt_home(repo, room, member, task)?.map(PathBuf::from),
        })
    }
    pub fn unknown_home_refusal(&self) -> SessionResult<()> {
        if self.served.is_none() && self.recorded.is_empty() && self.admitted.is_none() {
            return Err(AuthorityRefusal::with_context(
                "member_home_unknown",
                Some("profile"),
                Some(&self.profile),
            ));
        }
        Ok(())
    }
    pub fn moved_attempt_gone(&self, absent: impl Fn(&Path) -> bool) -> bool {
        self.admitted
            .as_ref()
            .is_some_and(|a| self.served.as_ref().is_some_and(|s| s != a) && absent(a))
    }
    pub fn unsettled_legacy_homes(
        &self,
        absent: impl Fn(&Path) -> bool,
        mut released: impl FnMut(&Path) -> bool,
    ) -> Vec<PathBuf> {
        if self.admitted.is_some() {
            return vec![];
        }
        self.recorded
            .iter()
            .filter(|h| Some(*h) != self.served.as_ref() && !absent(h) && !released(h))
            .cloned()
            .collect()
    }
    pub fn unserved_member_stopped(
        &self,
        root: &Path,
        served_here: impl Fn(&Path) -> bool,
        absent: impl Fn(&Path) -> bool,
    ) -> bool {
        if let Some(a) = &self.admitted {
            if Some(a) != self.served.as_ref() {
                return absent(a);
            }
        }
        if self.served.as_deref().is_some_and(served_here)
            || self.unknown_home_refusal().is_err()
            || super::hosted_rooms::id(&self.profile, "profile").is_err()
        {
            return false;
        }
        let default = if self.profile == "default" {
            root.to_owned()
        } else {
            root.join("profiles").join(&self.profile)
        };
        self.recorded
            .iter()
            .chain(self.served.iter())
            .chain(std::iter::once(&default))
            .all(|h| absent(h))
    }
}
