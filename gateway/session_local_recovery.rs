//! Profile-bound receipt validation, route publication and transcript recovery.
use super::{
    session_contract::{AuthorityRefusal, SessionRef, SessionResult},
    session_route_recovery::MESSAGING_LANES,
};
use crate::{
    persistence::{
        authority::bindings::{local_session_id, SessionBinding, SessionBindingRepository},
        conversation::{
            messages::{ConversationRequest, MessageRepository, TranscriptView},
            sessions::SessionRepository,
        },
        core::{errors::PersistenceError, fences::AuthorityEpoch, identity::SessionId},
    },
    session_rules::route_entries::build_session_key,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

pub const RESUME_HISTORY_BYTES: usize = 3 * 1024 * 1024;
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn conflict() -> AuthorityRefusal {
    AuthorityRefusal::new("admission_conflict")
}
pub(super) fn refusal(error: PersistenceError) -> AuthorityRefusal {
    match error {
        PersistenceError::AuthorityRefusal(e) => e,
        e => AuthorityRefusal::new(e.refusal_reason().unwrap_or("storage_unavailable")),
    }
}
pub fn local_source(chat: &str, user: &str, profile: Option<&str>) -> Value {
    let mut source = json!({"platform":"local","chat_id":chat,"user_id":user,"chat_type":"dm"});
    if let Some(name) = profile {
        source["profile"] = json!(name)
    }
    source
}
pub struct LocalRecovery<'a, B, S> {
    pub bindings: &'a B,
    pub sessions: &'a S,
    pub profile_id: &'a str,
    pub profile_name: Option<&'a str>,
}
pub struct Prepared {
    pub binding: SessionBinding,
    pub source: Value,
    pub policy: Value,
}
pub struct RouteProof {
    snapshot: Option<Value>,
    stray: bool,
}
fn snapshot(entry: Option<&Value>) -> Option<Value> {
    entry.map(|v| json!([v["session_id"], v["origin"]]))
}
impl RouteProof {
    pub fn current(&self, entry: Option<&Value>) -> bool {
        snapshot(entry) == self.snapshot
    }
}
impl<B: SessionBindingRepository, S: SessionRepository> LocalRecovery<'_, B, S> {
    pub fn local_receipt_ids(&self) -> SessionResult<Vec<SessionId>> {
        self.bindings.boot_session_ids().map_err(refusal)
    }
    pub fn owned_receipt(&self, sid: &SessionId) -> SessionResult<(SessionBinding, Value)> {
        let binding = self.bindings.receipt(sid).map_err(refusal)?;
        self.checked_entry(sid, binding)
    }
    fn checked_entry(
        &self,
        sid: &SessionId,
        mut b: SessionBinding,
    ) -> SessionResult<(SessionBinding, Value)> {
        let expected = b
            .legacy_session_id
            .clone()
            .unwrap_or_else(|| local_session_id(&b.profile_id, &b.principal_id, &b.request_id).0);
        if b.profile_id != self.profile_id
            || b.principal_id.is_empty()
            || &b.session_id != sid
            || sid.0 != expected
        {
            return Err(storage());
        }
        let source = local_source(&expected, &b.principal_id, self.profile_name);
        let route =
            build_session_key(&source, false, false, self.profile_name).ok_or_else(storage)?;
        if b.entry.get("session_key").and_then(Value::as_str) != Some(b.route.as_str()) {
            return Err(storage());
        }
        let promote = b.route != route;
        if promote {
            if self
                .profile_name
                .is_none_or(|n| n == "default" || n.is_empty())
                || !b.route.starts_with("agent:main:local:")
                || build_session_key(&source, false, false, None).as_deref()
                    != Some(b.route.as_str())
            {
                return Err(storage());
            }
            b.route = route.clone();
            b.entry.insert("session_key".into(), json!(route));
        }
        let origin = b
            .entry
            .get_mut("origin")
            .filter(|o| o.is_object())
            .ok_or_else(storage)?;
        if origin.get("profile").is_none()
            || promote && matches!(origin["profile"].as_str(), None | Some("" | "default"))
        {
            if let Some(name) = self.profile_name {
                origin["profile"] = json!(name)
            }
        }
        if ["platform", "chat_id", "user_id", "chat_type", "profile"]
            .iter()
            .any(|k| origin[*k] != source[*k])
            || origin.as_object().is_none_or(|m| {
                m.iter().any(|(k, v)| {
                    source.get(k).is_none() && !v.is_null() && v != &Value::Bool(false) && v != ""
                })
            })
        {
            return Err(storage());
        }
        let target = b.current_target();
        let row = self
            .sessions
            .get(target.clone())
            .map_err(|_| storage())?
            .ok_or_else(storage)?;
        if row.session_id != target
            || row.session_key.as_deref() != Some(route.as_str())
            || row.chat_id.as_deref() != Some(expected.as_str())
            || row.user_id.as_deref() != Some(b.principal_id.as_str())
        {
            return Err(storage());
        }
        Ok((b, source))
    }
    pub fn restorable_receipt(
        &self,
        sid: &SessionId,
        policy: impl FnOnce(&Value) -> SessionResult<Value>,
    ) -> SessionResult<Prepared> {
        let (b, _) = self.owned_receipt(sid)?;
        let judged = self.bindings.restorable(&b).map_err(refusal)?;
        let (binding, source) = self.checked_entry(sid, judged)?;
        let policy = policy(&Value::Object(binding.policy.clone()))?;
        Ok(Prepared {
            binding,
            source,
            policy,
        })
    }
    pub fn prepare_local_session(
        &self,
        sid: &SessionId,
        catch_up: Option<AuthorityEpoch>,
        restore_policy: impl FnOnce(&Value) -> SessionResult<Value>,
    ) -> SessionResult<Prepared> {
        let (mut binding, mut source) = self.owned_receipt(sid)?;
        if self
            .bindings
            .compression_adoptable(&binding)
            .map_err(refusal)?
        {
            let epoch = catch_up.ok_or_else(|| {
                AuthorityRefusal::with_context(
                    "storage_unavailable",
                    Some("compression"),
                    Some("catch-up pending"),
                )
            })?;
            self.bindings
                .adopt_untracked_compression(epoch, sid, &binding)
                .map_err(refusal)?;
            (binding, source) = self.owned_receipt(sid)?;
        }
        let policy = restore_policy(&Value::Object(binding.policy.clone()))?;
        self.bindings.validate_lineage(&binding).map_err(refusal)?;
        Ok(Prepared {
            binding,
            source,
            policy,
        })
    }
    pub fn prove_route(
        &self,
        b: &SessionBinding,
        current: Option<&Value>,
    ) -> SessionResult<RouteProof> {
        let mut stray = false;
        if let Some(item) = current {
            let target = item["session_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(storage)?;
            if target != b.session_id.0 && !b.lineage.iter().any(|s| s.0 == target) {
                stray = !self.bindings.target_has_history(target).map_err(refusal)?;
            }
        }
        Ok(RouteProof {
            snapshot: snapshot(current),
            stray,
        })
    }
    pub fn stored_transcript_target(&self, sid: &SessionId) -> SessionResult<SessionId> {
        Ok(self.owned_receipt(sid)?.0.current_target())
    }
    pub fn reopen_local_session(
        &self,
        sid: &SessionId,
        reconcile: impl FnOnce(&SessionId) -> SessionResult<()>,
    ) -> SessionResult<()> {
        let target = self.stored_transcript_target(sid)?;
        reconcile(&target)?;
        if self
            .sessions
            .get(target.clone())
            .map_err(|_| storage())?
            .is_some_and(|r| r.end_reason.is_some())
        {
            self.sessions.reopen(target).map_err(|_| storage())?;
        }
        Ok(())
    }
    pub fn reset_local_session(
        &self,
        epoch: AuthorityEpoch,
        old: &Value,
        sid: &SessionId,
        now: f64,
        display: Option<&str>,
        entries: &mut HashMap<String, Value>,
    ) -> SessionResult<Option<Value>> {
        let route = old["session_key"].as_str().ok_or_else(storage)?;
        if old["origin"]["platform"] != "local" || !now.is_finite() || sid.0.is_empty() {
            return Err(conflict());
        }
        let parent = SessionId(old["session_id"].as_str().ok_or_else(storage)?.to_owned());
        let entry = json!({"session_key":route,"session_id":sid.0,"created_at":now,"updated_at":now,
            "origin":old["origin"],"platform":"local","chat_type":old["chat_type"],
            "display_name":display.or_else(||old["display_name"].as_str()),"is_fresh_reset":true});
        self.bindings
            .reset_target(epoch, &parent, entry.as_object().ok_or_else(storage)?)
            .map_err(refusal)?;
        if entries
            .get(route)
            .is_none_or(|v| v["session_id"] != old["session_id"])
        {
            return Ok(None);
        }
        entries.insert(route.into(), entry.clone());
        Ok(Some(entry))
    }
    pub fn release_handed_off_receipts(
        &self,
        epoch: AuthorityEpoch,
    ) -> SessionResult<HashMap<String, (String, String)>> {
        self.bindings
            .release_handed_off_receipts(
                epoch,
                &MESSAGING_LANES.iter().map(|s| s.to_string()).collect(),
            )
            .map_err(refusal)
    }
}
#[derive(Default)]
pub struct LocalRoutes {
    pub entries: HashMap<String, Value>,
    pub live: HashMap<String, Value>,
    pub policies: HashMap<String, Value>,
    pub revision: HashMap<String, u64>,
    pub pending_policy: HashSet<String>,
}
impl LocalRoutes {
    /// Evict by physical target as well as by logical id. Preserve a route
    /// already reassigned to a different conversation.
    pub fn retire_deleted(&mut self, ids: &[String]) -> Vec<String> {
        let ids: HashSet<_> = ids.iter().map(String::as_str).collect();
        let mut removed = Vec::new();
        self.entries.retain(|route, entry| {
            if entry["session_id"]
                .as_str()
                .is_some_and(|id| ids.contains(id))
            {
                removed.push(route.clone());
                false
            } else {
                true
            }
        });
        for id in ids {
            if let Some(live) = self.live.remove(id) {
                if let Some(route) = live["route"]
                    .as_str()
                    .filter(|r| !self.entries.contains_key(*r))
                {
                    removed.push(route.to_owned())
                }
            }
            self.policies.remove(id);
            self.pending_policy.remove(id);
            self.revision.remove(id);
        }
        removed.sort();
        removed.dedup();
        removed
    }

    /// A reset installs the complete new entry. Reusing a live entry here
    /// would leak counters and other transient state into the next chat.
    pub fn publish_reset(
        &mut self,
        binding: &SessionBinding,
        generation: i64,
    ) -> SessionResult<()> {
        let sid = &binding.session_id.0;
        let target = binding.current_target();
        let mut entry = Value::Object(binding.entry.clone());
        if generation <= 0
            || entry["session_key"] != binding.route
            || entry["is_fresh_reset"] != true
            || binding.lineage.last() != Some(&target)
            || binding.lineage.len() < 2
        {
            return Err(conflict());
        }
        let source = &entry["origin"];
        if source["platform"] != "local"
            || source["chat_id"] != *sid
            || source["user_id"] != binding.principal_id
        {
            return Err(storage());
        }
        let mut live = self.live.get(sid).cloned().unwrap_or_else(|| json!({}));
        if !live.is_object()
            || live["history_mount"] == true
            || self.pending_policy.contains(sid)
            || live.get("route").is_some_and(|r| r != &binding.route)
            || live["execution_generation"]
                .as_i64()
                .is_some_and(|g| g > generation)
        {
            return Err(conflict());
        }
        if let Some(old) = self.entries.get(&binding.route) {
            let current = old["session_id"].as_str().ok_or_else(storage)?;
            if !binding.lineage.iter().any(|id| id.0 == current) {
                return Err(conflict());
            }
            if current == target.0 && live["execution_generation"] == generation {
                // An exact retry can arrive after the first new turn.
                return Ok(());
            }
        }
        if let Some(origin) = live.get("source") {
            if ["platform", "chat_id", "user_id"]
                .iter()
                .any(|k| origin[*k] != source[*k])
            {
                return Err(conflict());
            }
            entry["origin"] = origin.clone();
        } else {
            live["source"] = source.clone()
        }
        live["route"] = json!(binding.route);
        live["history_mount"] = json!(false);
        live["execution_generation"] = json!(generation);
        live["compression_count"] = json!(0);
        self.entries.insert(binding.route.clone(), entry);
        self.live.insert(sid.clone(), live);
        self.policies
            .entry(sid.clone())
            .or_insert_with(|| Value::Object(binding.policy.clone()));
        let revision = self.revision.entry(sid.clone()).or_default();
        *revision = revision.saturating_add(1);
        Ok(())
    }
    pub fn publish_local_session(
        &mut self,
        prepared: Prepared,
        proof: RouteProof,
        startup: bool,
    ) -> SessionResult<SessionRef> {
        let Prepared {
            binding: b,
            source,
            policy,
        } = prepared;
        let sid = &b.session_id.0;
        let target = b.current_target();
        let existing = self.entries.get(&b.route);
        if !proof.current(existing) {
            return Err(conflict());
        }
        let live = self.live.get(sid).filter(|v| v["history_mount"] != true);
        if let Some(live) = live {
            if live["source"] != source {
                return Err(storage());
            }
            if self.policies.get(sid) != Some(&policy)
                && (startup || self.pending_policy.contains(sid) || live["mutation_locked"] == true)
            {
                return Err(AuthorityRefusal::with_context(
                    "storage_unavailable",
                    Some("policy"),
                    Some("local policy publication pending"),
                ));
            }
        }
        let mut entry = Value::Object(b.entry);
        if let Some(v) = existing {
            let current = v["session_id"].as_str().ok_or_else(storage)?;
            if current != target.0
                && !proof.stray
                && (live.is_none() || !b.lineage.iter().any(|id| id.0 == current))
            {
                return Err(conflict());
            }
            if !proof.stray {
                if live.is_some() {
                    entry = v.clone()
                } else if let Some(flag) = v.get("yolo") {
                    entry["yolo"] = flag.clone()
                }
            }
        }
        entry["session_id"] = json!(target.0);
        entry["origin"] = source.clone();
        self.entries.insert(b.route.clone(), entry);
        if live.is_none() {
            let item = self.live.entry(sid.clone()).or_insert_with(|| json!({}));
            item["source"] = source;
            item["route"] = json!(b.route);
            item["history_mount"] = json!(false);
            let n = self.revision.entry(sid.clone()).or_default();
            *n = n.saturating_add(1);
        }
        self.policies.insert(sid.clone(), policy);
        Ok(SessionRef {
            profile_id: b.profile_id,
            session_id: sid.clone(),
        })
    }
}
fn row_id(row: &Value) -> SessionResult<i64> {
    row["_row_id"].as_i64().ok_or_else(storage)
}
fn ids(rows: &[Value]) -> SessionResult<HashSet<i64>> {
    rows.iter().map(row_id).collect()
}
fn encoded_len(v: &Value) -> usize {
    let overhead = match v {
        Value::Object(m) => m.len() + m.len().saturating_sub(1),
        Value::Array(a) => a.len().saturating_sub(1),
        _ => 0,
    };
    match v {
        Value::Object(m) => {
            2 + overhead
                + m.iter()
                    .map(|(k, v)| encoded_len(&json!(k)) + encoded_len(v))
                    .sum::<usize>()
        }
        Value::Array(a) => 2 + overhead + a.iter().map(encoded_len).sum::<usize>(),
        _ => v
            .to_string()
            .encode_utf16()
            .map(|u| if u < 127 { 1 } else { 6 })
            .sum(),
    }
}
pub fn fit_archive(live: &[Value], display: Vec<Value>) -> SessionResult<(Vec<Value>, bool)> {
    let current = ids(live)?;
    let mut used: usize = live.iter().map(encoded_len).sum();
    let mut cut = false;
    let mut rows = vec![];
    for row in display.into_iter().rev() {
        if !current.contains(&row_id(&row)?) {
            used = used.saturating_add(encoded_len(&row));
            cut |= used > RESUME_HISTORY_BYTES;
            if cut {
                continue;
            }
        }
        rows.push(row);
    }
    rows.reverse();
    Ok((rows, cut))
}
pub fn merge_live_in_stored_order(
    display: Vec<Value>,
    mut live: Vec<Value>,
    truncated: bool,
) -> SessionResult<Vec<Value>> {
    let current = ids(&live)?;
    let mut groups = VecDeque::new();
    let mut pending = vec![];
    let mut shown = HashMap::new();
    for mut row in display {
        let id = row_id(&row)?;
        if current.contains(&id) {
            groups.push_back(std::mem::take(&mut pending));
            shown.insert(id, row);
        } else {
            row["archived"] = json!(true);
            pending.push(row)
        }
    }
    live.sort_by_key(|r| r["_row_id"].as_i64());
    let mut rows = vec![];
    for mut row in live {
        if let Some(old) = shown.get(&row_id(&row)?) {
            rows.extend(groups.pop_front().ok_or_else(storage)?);
            if let Some(stamp) = old.get("timestamp") {
                row["timestamp"] = stamp.clone()
            }
        }
        rows.push(row);
    }
    rows.extend(pending);
    for row in &mut rows {
        let id = row
            .as_object_mut()
            .and_then(|m| m.remove("_row_id"))
            .ok_or_else(storage)?;
        row["row_id"] = id;
    }
    if truncated && !rows.is_empty() {
        rows[0]["archived_truncated"] = json!(true)
    }
    Ok(rows)
}
pub fn local_history<M: MessageRepository>(
    messages: &M,
    target: &SessionId,
    limit: i64,
    is_too_large: impl Fn(&M::Error) -> bool,
) -> SessionResult<Vec<Value>> {
    let read = |display: bool| -> SessionResult<Vec<Value>> {
        let req = ConversationRequest {
            view: if display {
                TranscriptView::Display
            } else {
                TranscriptView::Active
            },
            include_lineage: display,
            include_row_ids: true,
            repair_alternation: false,
        };
        Ok(messages
            .read_conversation(target.clone(), req)
            .map_err(|_| storage())?
            .iter()
            .map(|m| m.as_openai_message())
            .collect())
    };
    for _ in 0..2 {
        let original = read(false)?;
        let display = match messages.assert_resume_safe(target.clone(), limit, false) {
            Ok(_) => read(true)?,
            Err(e) if is_too_large(&e) => vec![],
            Err(_) => return Err(storage()),
        };
        let live = read(false)?;
        if !ids(&original)?.is_subset(&ids(&live)?) {
            continue;
        }
        let (rows, cut) = fit_archive(&live, display)?;
        return merge_live_in_stored_order(rows, live, cut);
    }
    Err(conflict())
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        origin,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        platform,
    }
    Receipt {
        entry,
        route,
    }
}

crate::native::inputs::required! {
    Adopted {
        policy,
    }
    Parsed {
        chat_id,
    }
    Receipt {
        entry,
        legacy_session_id,
        policy,
        principal_id,
        profile_id,
        request_id,
        route,
        session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Receipt {
        legacy_session_id ["legacy_session_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        session_key,
    }
    Origin {
        profile,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_session_key ["session_key"],
    }
    Origin {
        set_profile ["profile"],
    }
    Receipt {
        set_legacy_session_id ["legacy_session_id"],
        set_route ["route"],
    }
}
