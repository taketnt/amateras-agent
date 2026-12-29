//! Rebuild a messaging route from the current owner or a stored conversation row.
use super::session_contract::{AuthorityRefusal, SessionRef, SessionResult};
use crate::{
    persistence::{
        authority::{bindings::SessionBindingRepository, vocabulary::LEGACY_LOCAL_SOURCES},
        conversation::sessions::{SessionRecord, SessionRepository},
        core::identity::SessionId,
    },
    session_keys::profile_from_session_key,
    session_rules::legacy_local::{client_label, OwnerRule},
};
use serde_json::{json, Value};
use std::collections::HashMap;

pub const MESSAGING_LANES: &[&str] = &["slack", "a2a", "teams", "google_chat", "line"];
pub fn messaging_platform(label: &str) -> bool {
    MESSAGING_LANES.contains(&label)
}
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn row_entry(row: &SessionRecord, route: &str, profile: Option<&str>, now: f64) -> Option<Value> {
    let source = match &row.origin {
        Some(v)
            if v.get("platform").is_some_and(Value::is_string) && v.get("chat_id").is_some() =>
        {
            json!(v)
        }
        _ => {
            let mut source = json!({"platform":row.source,"chat_id":row.chat_id.as_deref()?,"user_id":row.user_id,
                "chat_type":row.chat_type.as_deref().unwrap_or("dm"),"thread_id":row.thread_id,"chat_name":row.display_name});
            if let Some(profile) = profile {
                source["profile"] = json!(profile)
            }
            source
        }
    };
    if source["platform"] != row.source
        || source["chat_id"].as_str().is_none_or(str::is_empty)
        || source["profile"].as_str().unwrap_or("default") != profile.unwrap_or("default")
    {
        return None;
    }
    let stamp = if row.started_at == 0.0 {
        now
    } else {
        row.started_at
    };
    Some(
        json!({"session_key":route,"session_id":row.session_id.0,"created_at":stamp,"updated_at":stamp,
        "origin":source,"platform":row.source,"chat_type":source["chat_type"],"transport_profile":row.transport_profile}),
    )
}
pub struct MountPlan {
    pub target: SessionRef,
    pub route: String,
    pub entry: Value,
    pub detached: bool,
    pub routed: bool,
}
pub struct RecoveryRoutes<'a, R> {
    pub sessions: &'a R,
    pub profile_id: &'a str,
    pub profile_name: Option<&'a str>,
    pub entries: &'a HashMap<String, Value>,
    pub logical_owner: &'a dyn Fn(&str) -> SessionResult<String>,
}
impl<R: SessionRepository> RecoveryRoutes<'_, R> {
    fn row(&self, sid: &str) -> SessionResult<Option<SessionRecord>> {
        self.sessions
            .get(SessionId(sid.into()))
            .map_err(|_| storage())
    }
    fn another(&self, sid: &str, route: &str) -> SessionResult<bool> {
        match self.entries.get(route) {
            Some(entry) => {
                Ok((self.logical_owner)(entry["session_id"].as_str().ok_or_else(storage)?)? != sid)
            }
            None => Ok(false),
        }
    }
    pub fn mount_plan(&self, sid: &str, now: f64) -> SessionResult<Option<MountPlan>> {
        let Some(row) = self.row(sid)? else {
            return Ok(None);
        };
        let Some(route) = row.session_key.as_deref().filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        if !messaging_platform(&row.source)
            || (self.logical_owner)(sid)? != sid
            || profile_from_session_key(route) != Some(self.profile_name.unwrap_or("default"))
        {
            return Ok(None);
        }
        let detached = self.another(sid, route)?;
        let existing = self.entries.get(route).filter(|e| {
            !detached
                && e["origin"].is_object()
                && e["origin"]["platform"] == row.source
                && e["session_key"] == route
        });
        let Some(entry) = existing
            .cloned()
            .or_else(|| row_entry(&row, route, self.profile_name, now))
        else {
            return Ok(None);
        };
        Ok(Some(MountPlan {
            target: SessionRef {
                profile_id: self.profile_id.into(),
                session_id: sid.into(),
            },
            route: route.into(),
            entry,
            detached,
            routed: existing.is_some(),
        }))
    }
    pub fn restore_routed_session(
        &self,
        sid: &str,
        now: f64,
        publish_if_open: impl FnOnce(&MountPlan) -> SessionResult<()>,
    ) -> SessionResult<Option<SessionRef>> {
        let Some(plan) = self.mount_plan(sid, now)? else {
            return Ok(None);
        };
        publish_if_open(&plan)?;
        Ok(Some(plan.target))
    }
    pub fn messaging_owner_ref(&self, sid: &str) -> SessionResult<SessionRef> {
        let session_id = if self.row(sid)?.is_some_and(|r| {
            r.session_key.as_ref().is_some_and(|s| !s.is_empty()) && messaging_platform(&r.source)
        }) {
            (self.logical_owner)(sid)?
        } else {
            sid.into()
        };
        Ok(SessionRef {
            profile_id: self.profile_id.into(),
            session_id,
        })
    }
    pub fn handed_off_ref(
        &self,
        sid: &str,
        rule: Option<&OwnerRule>,
        now: f64,
    ) -> SessionResult<Option<SessionRef>> {
        let target = self.messaging_owner_ref(sid)?;
        let Some(created) = self.row(&target.session_id)?.and_then(|r| r.created_source) else {
            return Ok(None);
        };
        if (LEGACY_LOCAL_SOURCES.contains(&created.as_str()) || client_label(&created, rule))
            && self.mount_plan(&target.session_id, now)?.is_some()
        {
            Ok(Some(target))
        } else {
            Ok(None)
        }
    }
    pub fn superseded_hand_off(&self, sid: &str, detached: bool) -> SessionResult<bool> {
        if detached {
            return Ok(true);
        }
        match self.row(sid)?.and_then(|r| r.session_key) {
            Some(route) => self.another(sid, &route),
            None => Ok(false),
        }
    }
}
pub fn conversation_head(
    bindings: &impl SessionBindingRepository,
    sid: &SessionId,
) -> SessionResult<(Option<SessionId>, SessionId)> {
    bindings.handoff_head(sid).map_err(|_| storage())
}
pub fn follow_hand_off(
    live: &mut HashMap<String, Value>,
    source: &Value,
    route: &str,
    owner: &str,
    previous: Option<&str>,
    mut release: impl FnMut(&str),
    mut publish: impl FnMut(&Value, &str, &str),
) {
    let mut held = false;
    if let Some(old) = previous {
        if let Some(entry) = live
            .get_mut(old)
            .filter(|v| v["source"]["platform"] == "local")
        {
            held = true;
            if owner != old {
                entry["source"] = source.clone();
                entry["route"] = json!(route);
                if source["platform"] != "local" {
                    release(old)
                }
            }
        }
    }
    if held || live.contains_key(owner) {
        publish(source, owner, route)
    }
}
