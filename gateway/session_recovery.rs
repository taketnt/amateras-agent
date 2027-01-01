//! Profile-aware reconstruction of gateway entries from peer and conversation rows.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_controls::{denied, invalid, text},
    session_lifecycle::{
        discard_active_turn_marker, is_delegate_child_row, reset_resume, CHAT_ADOPTED_MARKER,
    },
};
use crate::{
    cron::jobs_time::utc_iso,
    persistence::{
        conversation::sessions::{
            NewSession, SessionLineageKind, SessionQuery, SessionRepository, SessionWindow,
        },
        core::identity::SessionId,
        gateway::routing::{RecordSessionPeerRequest, RecoveredPeerSession, RoutingRepository},
    },
    session_keys::profile_from_session_key,
    session_rules::route_entries::build_session_key,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
const MAX_DELEGATE_PROVENANCE_HOPS: usize = 16;
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn messaging(platform: &str) -> bool {
    matches!(platform, "slack" | "a2a" | "teams" | "google_chat" | "line")
}
pub fn poisoned_route_owner(
    repo: &impl SessionRepository,
    key: &str,
    sid: &SessionId,
) -> SessionResult<Option<SessionId>> {
    let Some(mut row) = repo.get(sid.clone()).map_err(|_| storage())? else {
        return Ok(None);
    };
    if !is_delegate_child_row(&row) {
        return Ok(None);
    }
    let mut chain = HashSet::from([sid.0.clone()]);
    let started = row.started_at;
    while is_delegate_child_row(&row) {
        let Some(parent) = row
            .model_config
            .get("_delegate_from")
            .and_then(Value::as_str)
        else {
            return Ok(None);
        };
        if parent.is_empty()
            || chain.len() > MAX_DELEGATE_PROVENANCE_HOPS
            || !chain.insert(parent.to_owned())
        {
            return Ok(None);
        }
        let Some(next) = repo.get(SessionId(parent.into())).map_err(|_| storage())? else {
            return Ok(None);
        };
        row = next;
    }
    if row.session_key.as_deref() != Some(key)
        || row.started_at > started
        || row
            .ended_at
            .is_some_and(|t| t < started || row.end_reason.as_deref() != Some("session_switch"))
    {
        return Ok(None);
    }
    let query = SessionQuery {
        session_key: Some(key.into()),
        include_children: true,
        project_compression_tips: false,
        include_archived: true,
        include_hidden: true,
        ..SessionQuery::default()
    };
    for item in repo
        .list_sessions(
            query,
            SessionWindow {
                limit: None,
                offset: 0,
            },
            true,
            false,
        )
        .map_err(|_| storage())?
    {
        let other = item.session;
        if chain.contains(&other.session_id.0)
            || other.session_key.as_deref() != Some(key)
            || is_delegate_child_row(&other)
        {
            continue;
        }
        if other.ended_at.is_none()
            || other.started_at > row.started_at
            || row
                .ended_at
                .is_some_and(|t| other.ended_at.is_some_and(|e| e > t))
        {
            return Ok(None);
        }
    }
    Ok(Some(row.session_id))
}
pub fn owner_route_entry(mut entry: Value, owner: &SessionId) -> SessionResult<Value> {
    if !entry.is_object() || owner.0.is_empty() {
        return Err(invalid());
    }
    entry["session_id"] = json!(owner.0);
    discard_active_turn_marker(&mut entry);
    reset_resume(&mut entry);
    entry["suspended"] = json!(false);
    Ok(entry)
}
pub fn adopt_delegate_row(repo: &impl SessionRepository, sid: &SessionId) -> SessionResult<bool> {
    if !repo
        .get(sid.clone())
        .map_err(|_| storage())?
        .as_ref()
        .is_some_and(is_delegate_child_row)
    {
        return Ok(false);
    }
    repo.patch_model_config(
        sid.clone(),
        HashMap::from([(CHAT_ADOPTED_MARKER.into(), Some(json!(true)))]),
    )
    .map_err(|_| storage())?;
    Ok(true)
}
pub struct RecoveryConfig {
    pub multiplex_profiles: bool,
    pub active_profile: String,
    pub group_sessions_per_user: bool,
    pub thread_sessions_per_user: bool,
    pub claimed_legacy_slack_keys: HashSet<String>,
}
impl Default for RecoveryConfig {
    fn default() -> Self {
        Self {
            multiplex_profiles: false,
            active_profile: "default".into(),
            group_sessions_per_user: true,
            thread_sessions_per_user: false,
            claimed_legacy_slack_keys: HashSet::new(),
        }
    }
}
fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v[k].as_str().filter(|s| !s.is_empty())
}
impl RecoveryConfig {
    pub fn recovered_row_allowed_for_active_profile(
        &self,
        requested: &str,
        recovered: Option<&str>,
    ) -> bool {
        let Some(old) = recovered.filter(|s| !s.is_empty() && *s != requested) else {
            return true;
        };
        let Some(profile) = profile_from_session_key(old) else {
            return true;
        };
        if self.multiplex_profiles {
            profile_from_session_key(requested) == Some(profile)
        } else {
            self.active_profile == profile
        }
    }
    pub fn generate_session_key(&self, source: &Value) -> SessionResult<String> {
        let platform = text(&source["platform"])?;
        if !messaging(platform) && !matches!(platform, "local" | "api_server") {
            return Err(denied());
        }
        let profile = if self.multiplex_profiles {
            Some(
                field(source, "session_key_profile")
                    .or_else(|| field(source, "profile"))
                    .unwrap_or(&self.active_profile),
            )
        } else {
            None
        };
        build_session_key(
            source,
            self.group_sessions_per_user,
            self.thread_sessions_per_user,
            profile,
        )
        .ok_or_else(invalid)
    }
    pub fn legacy_slack_session_key(&self, source: &Value) -> Option<String> {
        if source["platform"] != "slack" || field(source, "scope_id").is_none() {
            return None;
        }
        let mut unscoped = source.clone();
        unscoped["scope_id"] = Value::Null;
        unscoped["guild_id"] = Value::Null;
        self.generate_session_key(&unscoped).ok()
    }
    pub fn query_recoverable_row(
        &mut self,
        repo: &impl RoutingRepository,
        source: &Value,
    ) -> SessionResult<Option<(Value, bool)>> {
        let key = self.generate_session_key(source)?;
        let legacy = self
            .legacy_slack_session_key(source)
            .filter(|old| old != &key);
        let platform = text(&source["platform"])?;
        let find = |k: &str, fallback: bool| {
            repo.latest_session_for_peer(
                platform,
                field(source, "user_id"),
                Some(k),
                if fallback {
                    field(source, "chat_id")
                } else {
                    None
                },
                if fallback {
                    field(source, "chat_type")
                } else {
                    None
                },
                field(source, "thread_id"),
            )
            .map_err(|_| storage())
        };
        let mut row = find(&key, legacy.is_none())?;
        let mut migrated = false;
        if row.is_none() {
            if let Some(old) =
                legacy.filter(|old| self.claimed_legacy_slack_keys.insert(old.clone()))
            {
                row = find(&old, false)?;
                migrated = row.is_some();
            }
        }
        let Some(found) = row else { return Ok(None) };
        if !self
            .recovered_row_allowed_for_active_profile(&key, found.session.session_key.as_deref())
            || !recovered_row_matches_source_scope(&found, source)
        {
            return Ok(None);
        }
        Ok(Some((
            create_entry_from_recovered_row(&found, &key, source),
            migrated,
        )))
    }
    pub fn recover_session_from_db(
        &mut self,
        routing: &impl RoutingRepository,
        sessions: &impl SessionRepository,
        source: &Value,
    ) -> SessionResult<Option<Value>> {
        let Some((entry, migrated)) = self.query_recoverable_row(routing, source)? else {
            return Ok(None);
        };
        let sid = text(&entry["session_id"])?;
        sessions
            .reopen(SessionId(sid.into()))
            .map_err(|_| storage())?;
        if migrated {
            record_gateway_session_peer(
                routing,
                sid,
                text(&entry["session_key"])?,
                source,
                text(&source["platform"])?,
                false,
            )?;
        }
        Ok(Some(entry))
    }
    pub fn adopt_legacy_slack_entry(
        &mut self,
        entries: &mut BTreeMap<String, Value>,
        source: &Value,
        commit: impl FnOnce(&str, &str, &Value) -> SessionResult<()>,
    ) -> SessionResult<bool> {
        let Some(old) = self.legacy_slack_session_key(source) else {
            return Ok(false);
        };
        let key = self.generate_session_key(source)?;
        if entries.contains_key(&key) {
            return Ok(false);
        }
        let Some(mut e) = entries.get(&old).cloned().filter(Value::is_object) else {
            return Ok(false);
        };
        let scope = &e["origin"]["scope_id"];
        if (if scope.is_null() {
            source["chat_type"] != "dm"
        } else {
            scope != &source["scope_id"]
        }) || !self.claimed_legacy_slack_keys.insert(old.clone())
        {
            return Ok(false);
        }
        e["session_key"] = json!(key);
        e["origin"] = source.clone();
        e["platform"] = json!("slack");
        e["chat_type"] = source["chat_type"].clone();
        if let Err(err) = commit(&old, &key, &e) {
            self.claimed_legacy_slack_keys.remove(&old);
            return Err(err);
        }
        entries.remove(&old);
        entries.insert(key, e);
        Ok(true)
    }
}
pub fn recovered_row_matches_source_scope(found: &RecoveredPeerSession, source: &Value) -> bool {
    if source["platform"] != "slack"
        || source["chat_type"] == "dm"
        || field(source, "scope_id").is_none()
    {
        return true;
    }
    found
        .session
        .origin
        .as_ref()
        .and_then(|v| v.get("scope_id").or_else(|| v.get("guild_id")))
        == Some(&source["scope_id"])
}
pub fn create_entry_from_recovered_row(
    found: &RecoveredPeerSession,
    key: &str,
    source: &Value,
) -> Value {
    let row = &found.session;
    let start = if row.started_at.is_finite() {
        row.started_at
    } else {
        0.0
    };
    let updated = row
        .last_activity_at
        .filter(|t| t.is_finite())
        .unwrap_or(start);
    json!({"session_id":row.session_id.0,"session_key":key,"created_at":utc_iso(start),"updated_at":utc_iso(updated),
        "origin":source,"display_name":source["chat_name"],"platform":source["platform"],"chat_type":source["chat_type"],
        "reset_had_activity":found.has_messages,"transport_profile":source["transport_profile"]})
}
pub fn resolve_session_id_for_key(
    repo: &impl RoutingRepository,
    entries: &BTreeMap<String, Value>,
    key: &str,
    not_after: Option<f64>,
) -> SessionResult<Option<String>> {
    if key.is_empty() {
        return Ok(None);
    }
    if let Some(sid) = entries.get(key).and_then(|v| field(v, "session_id")) {
        return Ok(Some(sid.into()));
    }
    let Some(platform) = key
        .strip_prefix("agent:")
        .and_then(|s| s.split(':').nth(1))
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let Some(row) = repo
        .latest_session_for_peer(platform, None, Some(key), None, None, None)
        .map_err(|_| storage())?
    else {
        return Ok(None);
    };
    if not_after.is_some_and(|t| row.session.started_at.floor() > t.trunc()) {
        return Ok(None);
    }
    Ok(Some(row.session.session_id.0))
}
pub fn record_gateway_session_peer(
    repo: &impl RoutingRepository,
    sid: &str,
    key: &str,
    origin: &Value,
    storage_source: &str,
    ancestors: bool,
) -> SessionResult<()> {
    let raw = origin.to_string();
    repo.record_session_peer(RecordSessionPeerRequest {
        session_id: sid,
        session_key: Some(key),
        source: storage_source,
        user_id: field(origin, "user_id"),
        chat_id: field(origin, "chat_id"),
        chat_type: field(origin, "chat_type"),
        thread_id: field(origin, "thread_id"),
        display_name: field(origin, "chat_name"),
        origin_json: Some(&raw),
        include_compression_ancestors: ancestors,
        messaging_lane: messaging(storage_source),
        transport_profile: field(origin, "transport_profile"),
    })
    .map_err(|_| storage())
}
pub fn session_create_kwargs(
    sid: SessionId,
    key: &str,
    origin: &Value,
    source: &str,
    parent: Option<SessionId>,
) -> SessionResult<NewSession> {
    let get = |k: &str| field(origin, k).map(String::from);
    let data = origin
        .as_object()
        .ok_or_else(invalid)?
        .clone()
        .into_iter()
        .collect();
    Ok(NewSession {
        session_id: sid,
        source: source.into(),
        model: None,
        cwd: None,
        model_config: parent
            .as_ref()
            .map(|p| HashMap::from([("_reset_from".into(), json!(p.0))])),
        lineage_kind: if parent.is_some() {
            SessionLineageKind::Reset
        } else {
            SessionLineageKind::None
        },
        parent_session_id: parent,
        session_key: Some(key.into()),
        chat_id: get("chat_id"),
        chat_type: get("chat_type"),
        thread_id: get("thread_id"),
        user_id: get("user_id"),
        git_repo_root: None,
        system_prompt: None,
        display_name: get("chat_name"),
        origin: Some(data),
        transport_profile: get("transport_profile"),
        profile_name: get("profile"),
    })
}
pub fn finish_route_transition(
    sessions: &impl SessionRepository,
    routing: &impl RoutingRepository,
    end: Option<SessionId>,
    reason: &str,
    new: Option<NewSession>,
    after_reset: impl FnOnce(&SessionId) -> SessionResult<()>,
) -> SessionResult<()> {
    if let Some(sid) = end {
        sessions
            .promote_to_reset(sid.clone(), reason.into())
            .map_err(|_| storage())?;
        after_reset(&sid)?;
    }
    if let Some(spec) = new {
        let origin = json!(spec.origin);
        let key = spec.session_key.clone().ok_or_else(invalid)?;
        let source = spec.source.clone();
        let sid = sessions.create(spec).map_err(|_| storage())?;
        record_gateway_session_peer(routing, &sid.0, &key, &origin, &source, false)?;
    }
    Ok(())
}

crate::native::inputs::fields! {
    CreateKwargs {
        session_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        has_messages ["_has_messages"],
        id,
        last_activity_at,
        message_count || 0,
        started_at,
    }
}

crate::native::inputs::required! {
    DbCreateKwargs {
        session_id,
    }
    Peer {
        source,
    }
    Row {
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Origin {
        guild_id,
    }
    Recovered {
        origin_json || "",
        session_key || "",
    }
}

crate::native::inputs::edits! {
    Spec {
        pop_origin_json remove ["origin_json"],
    }
}

crate::native::inputs::checks! {
    Row {
        has_message_count ["message_count"] truthy,
    }
}
