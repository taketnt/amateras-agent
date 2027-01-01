//! Profile-bound API session creation and restoration. The gateway owner
//! serializes writes and supplies its canonical route generator.
use super::hosted_room_peer::HostedMemberDispatch;
pub use crate::persistence::authority::bindings::{api_generation_id, room_session_id};
use crate::persistence::{
    authority::{
        admissions::{raise_gate, AdmissionGate},
        bindings::{
            ApiBinding, ApiBindingInput, BindingResult, NewApiBinding, SessionBindingRepository,
        },
        runtime::{
            ApiGenerations, GenerationChain, GenerationPick, PinnedIdentity, RoomGenerations,
            SessionRuntimeRepository,
        },
    },
    core::{
        errors::{AuthorityRefusal, PersistenceError},
        fences::AuthorityEpoch,
        identity::SessionId,
    },
    sqlite::conversation::_store::sessions::{get_session, reopen_session},
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

pub(crate) fn refusal(reason: &str) -> PersistenceError {
    AuthorityRefusal::new(reason).into()
}
fn failure(_: rusqlite::Error) -> PersistenceError {
    refusal("storage_unavailable")
}
pub fn declared_api_session(
    bindings: &dyn SessionBindingRepository,
    db: &Connection,
    key: &str,
) -> BindingResult<Option<SessionId>> {
    if let Some(id) = bindings.declared_session(key)? {
        return Ok(Some(id));
    }
    db.query_row("SELECT id FROM sessions WHERE source='api_server' AND session_key=? ORDER BY started_at DESC,id DESC LIMIT 1",
        [key],|r|Ok(SessionId(r.get(0)?))).optional().map_err(failure)
}
pub fn implicit_api_session(
    runtime: &dyn SessionRuntimeRepository,
    sid: &str,
    request: Option<&str>,
) -> BindingResult<String> {
    let pinned = request.filter(|r| !r.is_empty()).map(|r| PinnedIdentity {
        principal_id: "api".into(),
        request_id: r.into(),
    });
    let chain = GenerationChain::ApiGenerations(ApiGenerations {
        session_id: sid.to_owned(),
    });
    Ok(runtime
        .first_generation(&chain, pinned.as_ref(), 0)?
        .session_id)
}
pub fn continued_api_session(
    runtime: Option<&dyn SessionRuntimeRepository>,
    sid: &str,
    request: Option<&str>,
) -> BindingResult<String> {
    if let Some(rt) = runtime.filter(|_| !sid.is_empty()) {
        implicit_api_session(rt, sid, request)
    } else {
        Ok(sid.into())
    }
}
pub fn hosted_member_session(
    runtime: &dyn SessionRuntimeRepository,
    identity: [String; 4],
) -> BindingResult<GenerationPick> {
    runtime.first_generation(
        &GenerationChain::RoomGenerations(RoomGenerations { identity }),
        None,
        0,
    )
}
pub fn api_storage_source(
    bindings: &dyn SessionBindingRepository,
    sid: &SessionId,
    fallback: &str,
) -> BindingResult<String> {
    if fallback == "api_server" {
        if let Some(b) = bindings.api_binding(sid)? {
            return Ok(b.storage_source);
        }
    }
    Ok(fallback.to_owned())
}
pub fn reopen_api_session(db: &mut Connection, physical_target: &str) -> BindingResult<bool> {
    if get_session(db, physical_target)
        .map_err(failure)?
        .is_some_and(|r| !r["end_reason"].is_null())
    {
        reopen_session(db, physical_target).map_err(failure)
    } else {
        Ok(false)
    }
}
pub struct ApiAuthority<'a> {
    pub bindings: &'a dyn SessionBindingRepository,
    pub runtime: &'a dyn SessionRuntimeRepository,
    pub db: &'a Connection,
    pub epoch: AuthorityEpoch,
    pub gate: AdmissionGate<'a>,
    pub profile_id: &'a str,
    pub profile: &'a str,
    pub transport_profile: &'a str,
    pub route_for: &'a dyn Fn(&Value) -> Option<String>,
}
pub struct BindApi<'a> {
    pub sid: &'a str,
    pub hosted_dispatch: Option<&'a Value>,
    pub declared_key: Option<&'a str>,
    pub caller_key: Option<&'a str>,
    pub walked_from: Option<&'a SessionId>,
    pub now: f64,
}
fn valid_sid(sid: &str) -> bool {
    !sid.trim().is_empty()
        && !matches!(sid, "." | "..")
        && !sid
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
}
impl ApiAuthority<'_> {
    pub fn bind_api_session(&self, input: &BindApi<'_>) -> BindingResult<ApiBinding> {
        raise_gate(self.gate)?;
        let sid = input.sid;
        if !valid_sid(sid)
            || self.profile_id.is_empty()
            || self.transport_profile.is_empty()
            || !input.now.is_finite()
        {
            return Err(refusal("invalid_params"));
        }
        let origin = json!({"platform":"api_server","chat_id":sid,"user_id":"api","chat_type":"dm","profile":self.profile});
        let route = (self.route_for)(&origin).ok_or_else(|| refusal("invalid_params"))?;
        let stamp = crate::cron::jobs_time::utc_iso(input.now);
        let entry = json!({"session_key":route,"session_id":sid,"origin":origin,"platform":"api_server",
            "transport_profile":self.transport_profile,"created_at":stamp,"updated_at":stamp});
        let mut receipt =
            json!({"profile_id":self.profile_id,"session_id":sid,"route":route,"entry":entry});
        let mut storage_source = "api_server";
        let mut title = None;
        if let Some(raw) = input.hosted_dispatch {
            let checked =
                HostedMemberDispatch::from_mapping(raw).map_err(|_| refusal("invalid_params"))?;
            let d = checked.as_mapping();
            if d["target_profile"] != self.profile {
                return Err(refusal("profile_mismatch"));
            }
            let identity = ["home_install_id", "room_id", "member_id", "target_profile"]
                .map(|k| d[k].as_str().unwrap_or_default().to_owned());
            let pick = hosted_member_session(self.runtime, identity.clone())?;
            if pick.session_id != sid {
                return Err(refusal("admission_conflict"));
            }
            storage_source = "bot_room";
            title = Some(format!("Group: {}", identity[1]));
            receipt["storage_source"] = json!(storage_source);
            receipt["room_identity"] = json!(identity);
            receipt["room_generation"] = json!(pick.generation);
        }
        let declared_key = input
            .declared_key
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(k) = &declared_key {
            receipt["declared_key"] = json!(k)
        }
        let object = |v: Value| {
            v.as_object()
                .cloned()
                .ok_or_else(|| refusal("invalid_params"))
        };
        let binding = NewApiBinding::new(ApiBindingInput {
            session_id: SessionId(sid.into()),
            route,
            storage_source: storage_source.into(),
            title,
            declared_key,
            caller_key: input
                .caller_key
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            origin: object(origin)?,
            entry: object(entry)?,
            receipt: object(receipt)?,
            started_at: input.now,
        })
        .map_err(|_| refusal("invalid_params"))?;
        self.bindings
            .bind_api(self.epoch, &binding, self.gate, input.walked_from)?;
        self.restore_api_session(sid)
    }
    pub fn restore_api_session(&self, sid: &str) -> BindingResult<ApiBinding> {
        if !valid_sid(sid) {
            return Err(refusal("invalid_params"));
        }
        let binding = self
            .bindings
            .api_binding(&SessionId(sid.into()))?
            .ok_or_else(|| refusal("not_found"))?;
        let entry = Value::Object(binding.entry.clone());
        let source = &entry["origin"];
        if binding.profile_id != self.profile_id
            || source["profile"] != self.profile
            || entry["transport_profile"] != self.transport_profile
        {
            return Err(refusal("profile_mismatch"));
        }
        let row = get_session(self.db, sid)
            .map_err(failure)?
            .ok_or_else(|| refusal("not_found"))?;
        if binding.session_id.0 != sid
            || entry["session_id"] != sid
            || source["platform"] != "api_server"
            || source["chat_id"] != sid
            || source["user_id"] != "api"
            || row["source"] != binding.storage_source
            || row["session_key"] != binding.route
            || row["chat_id"] != sid
            || row["user_id"] != source["user_id"]
            || entry["session_key"] != binding.route
            || (self.route_for)(source).as_deref() != Some(binding.route.as_str())
        {
            return Err(refusal("admission_conflict"));
        }
        if binding.storage_source == "bot_room" {
            let identity = binding
                .room_identity
                .as_ref()
                .ok_or_else(|| refusal("admission_conflict"))?;
            if identity[3] != self.profile
                || binding.room_generation < 0
                || room_session_id(
                    identity.each_ref().map(String::as_str),
                    binding.room_generation,
                )
                .0 != sid
                || (row["hidden"] != true && row["hidden"] != 1)
            {
                return Err(refusal("admission_conflict"));
            }
        } else if binding.storage_source != "api_server" {
            return Err(refusal("permission_denied"));
        }
        Ok(binding)
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_declared_key ["declared_key"],
        set_room_generation ["room_generation"],
    }
}
