//! Admission and replay of API turns. Runtime execution and observer sinks
//! belong to the gateway owner. This module never contacts a model provider.
use super::{
    hosted_room_peer::{GatewayRoomCatalog, HostedMemberDispatch},
    platforms::api_server_authority_runs::run_admission,
    session_api::{declared_api_session, refusal, ApiAuthority, BindApi},
    session_api_media::{commit_api_images, compact_settled_api_payloads, restore_api_images},
};
use crate::persistence::{
    authority::admissions::{
        raise_gate, AdmissionIntent, AdmissionRecord, AdmissionRepository, AdmissionStatus, Admit,
        ApiTargetClaim, ResultRow,
    },
    core::{errors::PersistenceError, identity::SessionId},
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

pub const SETTINGS_PREFIX: &str = "gateway.api.settings.v1.";
const SETTING_KEYS: &[&str] = &[
    "ephemeral_system_prompt",
    "requested_model",
    "requested_provider",
    "model_options",
    "route",
    "session_model",
    "confirmed_runtime_lock",
    "requested_runtime",
    "route_source",
    "room_dispatch",
    "room_execution_policy",
    "session_history_delivery",
];
fn invalid() -> PersistenceError {
    refusal("invalid_params")
}
fn denied() -> PersistenceError {
    refusal("permission_denied")
}
fn unavailable() -> PersistenceError {
    refusal("storage_unavailable")
}
pub fn api_settings(db: &Connection, sid: &str) -> ResultRow<Value> {
    let raw: Option<String> = db
        .query_row(
            "SELECT value FROM state_meta WHERE key=?",
            [format!("{SETTINGS_PREFIX}{sid}")],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| unavailable())?;
    match raw {
        Some(s) => serde_json::from_str(&s).map_err(|_| unavailable()),
        None => Ok(json!({})),
    }
}
pub fn valid_owner_scope(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn owns_api_run(db: &Connection, run_id: &str, owner: &str) -> bool {
    if !valid_owner_scope(owner) {
        return false;
    }
    let Ok(Some(row)) = run_admission(db, run_id, None) else {
        return false;
    };
    let Some(saved) = row["payload"]["api_turn_v1"]["run_owner_scope"].as_str() else {
        return false;
    };
    valid_owner_scope(saved)
        && saved
            .bytes()
            .zip(owner.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}
fn has_secret(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, item)| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "api_key"
                    | "authorization"
                    | "access_token"
                    | "refresh_token"
                    | "password"
                    | "cookie"
                    | "proxy-authorization"
            ) || has_secret(item)
        }),
        Value::Array(a) => a.iter().any(has_secret),
        _ => false,
    }
}
/// The authenticated adapter supplies the current catalog and an operation
/// check for the grant. A request cannot assert its own room authority.
pub struct Adapter<'a> {
    pub serving: bool,
    pub room_turns_only: bool,
    pub catalog: Option<&'a GatewayRoomCatalog>,
    pub authorize_room: &'a dyn Fn(&Value) -> bool,
    pub configured_routes: &'a Value,
    pub media_root: &'a Path,
    pub media_limit: usize,
}
pub fn check_api_settings(adapter: &Adapter<'_>, settings: &Value) -> ResultRow<()> {
    if !adapter.serving {
        return Err(refusal("runtime_draining"));
    }
    if settings
        .as_object()
        .ok_or_else(invalid)?
        .keys()
        .any(|k| !SETTING_KEYS.contains(&k.as_str()))
        || has_secret(settings)
    {
        return Err(invalid());
    }
    let raw = &settings["room_dispatch"];
    let policy = &settings["room_execution_policy"];
    if raw.is_null() {
        if !policy.is_null() {
            return Err(denied());
        }
        if adapter.room_turns_only {
            return Err(refusal("runtime_draining"));
        }
        return Ok(());
    }
    let dispatch = HostedMemberDispatch::from_mapping(raw).map_err(|_| invalid())?;
    let d = dispatch.as_mapping();
    let current = adapter.catalog.ok_or_else(denied)?.as_mapping();
    if current["installation_id"] != d["target_install_id"]
        || current["catalog_digest"] != d["capability_digest"]
        || &current["execution_policy"] != policy
        || policy["target_profile"] != d["target_profile"]
        || policy["policy_digest"] != d["execution_policy_digest"]
        || !(adapter.authorize_room)(d)
    {
        return Err(denied());
    }
    Ok(())
}
pub fn check_api_turn(
    adapter: &Adapter<'_>,
    payload: &Value,
    fallback: &Value,
) -> ResultRow<Value> {
    let Some(data) = payload.get("api_turn_v1") else {
        check_api_settings(adapter, fallback)?;
        return Ok(fallback.clone());
    };
    if data.as_object().ok_or_else(invalid)?.keys().any(|k| {
        !matches!(
            k.as_str(),
            "history"
                | "settings"
                | "turn_author"
                | "media"
                | "run_owner_scope"
                | "browser_control"
                | "resume_unanswered"
                | "durable_approvals"
        )
    }) || data
        .get("history")
        .is_none_or(|h| !h.is_null() && !h.is_array())
        || data.get("media").is_some_and(|v| !v.is_array())
        || data
            .get("run_owner_scope")
            .is_some_and(|v| !v.as_str().is_some_and(valid_owner_scope))
        || ["resume_unanswered", "durable_approvals"]
            .iter()
            .any(|&k| data.get(k).is_some_and(|v| v.as_bool() != Some(true)))
    {
        return Err(invalid());
    }
    let settings = if data["settings"].as_object().ok_or_else(invalid)?.is_empty() {
        fallback
    } else {
        &data["settings"]
    };
    check_api_settings(adapter, settings)?;
    if !settings["room_dispatch"].is_null()
        && payload["text"] != settings["room_dispatch"]["prompt"]
    {
        return Err(denied());
    }
    Ok(settings.clone())
}
pub fn api_session_vars(settings: &Value) -> Value {
    json!({"session_history_delivery":settings["session_history_delivery"].as_str().unwrap_or_default()})
}
pub fn api_runtime_locked(settings: &Value) -> bool {
    settings["confirmed_runtime_lock"] == true
}
fn generated_id(db: &Connection) -> ResultRow<String> {
    db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))
        .map_err(|_| unavailable())
}
fn nonempty(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}
/// Only the trusted adapter may supply settings and a normalized author.
pub fn admit_api_turn(
    authority: &ApiAuthority<'_>,
    repo: &impl AdmissionRepository,
    adapter: &Adapter<'_>,
    args: &Value,
    walked_from: Option<&SessionId>,
    now: f64,
) -> ResultRow<(AdmissionRecord, bool)> {
    raise_gate(authority.gate)?;
    let epoch = i64::try_from(authority.epoch.value()).map_err(|_| invalid())?;
    let caller = nonempty(&args["gateway_session_key"]);
    let declared = caller.filter(|_| args["bind_declared_conversation"] == true);
    let mut sid = match nonempty(&args["session_id"]) {
        Some(s) => s.to_owned(),
        None => generated_id(authority.db)?,
    };
    if let Some(k) = declared {
        if let Some(id) = declared_api_session(authority.bindings, authority.db, k)? {
            sid = id.0
        }
    }
    let client = nonempty(&args["request_id"]);
    let request = match client.or_else(|| nonempty(&args["active_run_id"])) {
        Some(r) => r.to_owned(),
        None => generated_id(authority.db)?,
    };
    let mut settings = json!({});
    for &key in SETTING_KEYS {
        settings[key] = args[key].clone()
    }
    if settings["route"].get("api_key").is_some() {
        let model = nonempty(&settings["requested_model"]).ok_or_else(denied)?;
        if adapter.configured_routes.get(model) != Some(&settings["route"]) {
            return Err(denied());
        }
        settings["route"]
            .as_object_mut()
            .ok_or_else(invalid)?
            .remove("api_key");
    }
    let content = &args["user_message"];
    if !(content.is_string() || content.is_array())
        || args.get("relay_metadata").is_some_and(|v| !v.is_null())
    {
        return Err(invalid());
    }
    let history = if args["history_from_session"] == true {
        Value::Null
    } else {
        args["conversation_history"].clone()
    };
    let mut payload = json!({"text":content,"api_turn_v1":{"history":history,"settings":settings}});
    let data = &mut payload["api_turn_v1"];
    if !args["run_owner_scope"].is_null() {
        data["run_owner_scope"] = args["run_owner_scope"].clone()
    }
    if !args["turn_author"].is_null() {
        if !args["turn_author"].is_object() || has_secret(&args["turn_author"]) {
            return Err(invalid());
        }
        data["turn_author"] = args["turn_author"].clone()
    }
    if args["resume_unanswered_turn"] == true {
        data["resume_unanswered"] = json!(true)
    }
    if args["durable_approvals"] == true {
        data["durable_approvals"] = json!(true)
    }
    check_api_turn(adapter, &payload, &json!({}))?;
    if content.is_array() {
        payload["api_turn_v1"]["media"] = json!(commit_api_images(
            adapter.media_root,
            content,
            adapter.media_limit
        )?);
    }
    let body = payload.as_object().ok_or_else(invalid)?;
    let intent = AdmissionIntent::Queue;
    if let Some(replayed) = repo.retired_replay(epoch, "api", &sid, &request, body, intent)? {
        return Ok((replayed, false));
    }
    let dispatch = settings.get("room_dispatch").filter(|v| !v.is_null());
    let binding = authority.bind_api_session(&BindApi {
        sid: &sid,
        declared_key: declared,
        caller_key: caller,
        hosted_dispatch: dispatch,
        walked_from,
        now,
    })?;
    if (binding.storage_source == "bot_room") != dispatch.is_some() {
        return Err(denied());
    }
    let target = ApiTargetClaim {
        settings: settings.as_object().ok_or_else(invalid)?.clone(),
        client_key: client.is_some(),
    };
    repo.admit(Admit {
        epoch,
        principal_id: "api",
        session_id: &sid,
        request_id: &request,
        payload: body,
        intent,
        gate: authority.gate,
        replaces: None,
        supersedes: None,
        api_target: Some(target),
        rewrite: None,
        hosted: None,
        fold: None,
        resumes_hold: false,
        inherits_hold_from: None,
        hold_result: None,
    })
}
pub fn prepare_api_execution(
    adapter: &Adapter<'_>,
    payload: &Value,
    fallback: &Value,
) -> ResultRow<Value> {
    let settings = check_api_turn(adapter, payload, fallback)?;
    let data = &payload["api_turn_v1"];
    let mut content = payload["text"].clone();
    if !data.is_null() && content.is_array() {
        content = restore_api_images(
            adapter.media_root,
            &content,
            data["media"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        )?;
    }
    Ok(
        json!({"settings":settings,"history":data["history"],"content":content,"turn_author":data["turn_author"],
        "resume_unanswered":data["resume_unanswered"]==true,"durable_approvals":data["durable_approvals"]==true}),
    )
}

#[derive(Default)]
pub struct Recovery {
    pub ready: Vec<String>,
    pub paused: Vec<(String, PersistenceError)>,
    pub compacted: usize,
}
/// Returns a schedule plan only. Unknown executions remain paused, including
/// sessions containing both unknown and queued turns.
pub fn recover_authority_api_turns(
    authority: &ApiAuthority<'_>,
    repo: &impl AdmissionRepository,
    adapter: &Adapter<'_>,
) -> ResultRow<Recovery> {
    raise_gate(authority.gate)?;
    let mut recovery = Recovery {
        compacted: compact_settled_api_payloads(repo, None)?,
        ..Recovery::default()
    };
    let targets = repo.pending_targets(&HashSet::from(["queued".to_owned()]), Some("api"))?;
    let mut ids: Vec<_> = targets.into_iter().collect();
    ids.sort();
    for sid in ids {
        let checked = (|| -> ResultRow<bool> {
            let binding = authority.restore_api_session(&sid)?;
            let pending = repo.list(&sid, true)?;
            if pending.iter().any(|r| r.status == AdmissionStatus::Unknown) {
                return Err(refusal("unknown_execution"));
            }
            let mut found = false;
            for row in pending
                .iter()
                .filter(|r| r.status == AdmissionStatus::Queued)
            {
                if row.principal_id != "api" || row.target_session_id != sid {
                    return Err(denied());
                }
                let payload = Value::Object(row.payload.clone());
                let settings =
                    check_api_turn(adapter, &payload, &api_settings(authority.db, &sid)?)?;
                let dispatch = &settings["room_dispatch"];
                if binding.storage_source == "bot_room" {
                    let id = binding.room_identity.as_ref().ok_or_else(denied)?;
                    if ["home_install_id", "room_id", "member_id", "target_profile"]
                        .iter()
                        .enumerate()
                        .any(|(i, &key)| dispatch[key] != id[i])
                    {
                        return Err(denied());
                    }
                } else if !dispatch.is_null() {
                    return Err(denied());
                }
                found = true;
            }
            Ok(found)
        })();
        match checked {
            Ok(true) => recovery.ready.push(sid),
            Ok(false) => (),
            Err(e) => recovery.paused.push((sid, e)),
        }
    }
    Ok(recovery)
}
/// None means an observer must continue waiting for the existing turn.
pub fn observe_api_turn(repo: &impl AdmissionRepository, id: &str) -> ResultRow<Option<Value>> {
    let row = repo.get(id)?.ok_or_else(|| refusal("not_found"))?;
    if row.principal_id != "api" {
        return Err(denied());
    }
    match row.status {
        AdmissionStatus::Unknown => return Err(refusal("unknown_execution")),
        AdmissionStatus::Terminal if row.outcome.as_deref() != Some("steering") => (),
        _ => return Ok(None),
    }
    if let Some(result) = repo.settled_result(id, None, None)?.and_then(|s| s.result) {
        return Ok(Some(Value::Object(result)));
    }
    let result = match row.outcome.as_deref() {
        Some("cancelled" | "interrupted") => {
            json!({"final_response":"","interrupted":true,"completed":false})
        }
        Some("steered") => json!({"final_response":"","completed":true,"steered":true}),
        _ => return Err(refusal("unknown_execution")),
    };
    Ok(Some(json!({"result":result,"usage":{}})))
}
/// One observer per admission and execution generation. The owner loop
/// invokes this under its live-generation guard.
pub struct ApiObserver {
    admission_id: String,
    generation: i64,
    seen: HashSet<String>,
}
impl ApiObserver {
    pub fn new(row: &AdmissionRecord) -> ResultRow<Self> {
        if row.principal_id != "api" || row.status != AdmissionStatus::Started {
            return Err(denied());
        }
        Ok(Self {
            admission_id: row.admission_id.clone(),
            generation: row.generation.ok_or_else(invalid)?,
            seen: HashSet::new(),
        })
    }
    pub fn event(&mut self, row: &AdmissionRecord, kind: &str, payload: &Value) -> Option<Value> {
        if row.status != AdmissionStatus::Started
            || row.admission_id != self.admission_id
            || row.generation != Some(self.generation)
        {
            return None;
        }
        let sink = match kind {
            "approval.request" | "clarify.request" => {
                if !self
                    .seen
                    .insert(nonempty(&payload["prompt_id"])?.to_owned())
                {
                    return None;
                }
                "control"
            }
            "approval.settled" | "clarify.settled" => "control",
            "message.delta" if !payload["text"].is_null() => "stream_delta_callback",
            "tool.start" => "tool_start_callback",
            "tool.complete" => "tool_complete_callback",
            "tool.started" | "tool.completed" => "tool_progress_callback",
            "status" => "status_callback",
            "reasoning" => "reasoning_callback",
            "interim_assistant" => "interim_assistant_callback",
            _ => return None,
        };
        Some(
            json!({"admission_id":self.admission_id,"generation":self.generation,
            "type":kind,"callback":sink,"payload":payload}),
        )
    }
}
pub fn approval_notification(prompt: &Value) -> Option<Value> {
    let id = nonempty(&prompt["prompt_id"])?;
    let mut map = prompt.as_object()?.clone();
    for key in ["kind", "prompt_id", "choices"] {
        map.remove(key);
    }
    let mut result = Value::Object(map);
    let allowed = |name: &str| {
        prompt["choices"]
            .as_array()
            .is_some_and(|list| list.iter().any(|choice| choice == name))
    };
    result["request_id"] = json!(id);
    result["allow_session"] = json!(allowed("session"));
    result["allow_permanent"] = json!(allowed("always"));
    Some(result)
}

crate::hermes_cli::config::readers! {
    Settings {
        room_dispatch,
        room_execution_policy,
        route,
        requested_model,
    }
}

crate::native::patterns::compiled!(OWNER_SCOPE_PATTERN, r#"\A(?:[0-9a-f]{64})\z"#);

crate::native::inputs::fields! {
    Kwargs {
        active_run_id,
        bind_declared_conversation,
        durable_approvals,
        history_from_session,
        request_id,
        resume_unanswered_turn,
        run_owner_scope,
        session_id,
        stream_delta_callback,
        tool_progress_callback,
        walked_from,
    }
    Options {
        confirmed_runtime_lock,
        requested_model,
        requested_provider,
        route,
        session_model,
    }
    Params {
        admission_id,
        payload || {},
        type_field ["type"],
    }
    Payload {
        prompt_id,
    }
    RuntimeKwargs {
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        media || [],
    }
    Result {
        final_response || "",
    }
}

crate::native::inputs::required! {
    Current {
        adapter,
        generation,
        settings,
        status,
    }
    Data {
        history,
        run_owner_scope,
        settings,
    }
    Frame {
        params,
    }
    Kwargs {
        relay_metadata,
        tool_progress_callback,
        user_message,
    }
    Params {
        type_field ["type"],
    }
    Payload {
        api_turn_v1,
        prompt_id,
        text,
    }
    Prompt {
        kind,
    }
    Row {
        admission_id,
        status,
    }
    Saved {
        result,
        usage,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Choices {
        always ["always"],
        session ["session"],
    }
    Data {
        run_owner_scope ["run_owner_scope"],
    }
    Payload {
        api_turn_v1 ["api_turn_v1"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Kwargs {
        request_id_or_active_run_id ["request_id", "active_run_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        durable_approvals => true,
        relay_metadata => {},
        resume_unanswered => true,
    }
    Execution {
        admission_id,
    }
    Kwargs {
        gateway_session_key,
        relay_metadata,
        room_dispatch,
    }
    Prompt {
        choices,
        prompt_id,
    }
    Settings {
        requested_model,
        room_dispatch,
        room_execution_policy,
        route,
    }
}

crate::native::inputs::assign! {
    Current {
        set_resolved_runtime ["resolved_runtime"],
    }
    Observer {
        set_tool_progress_callback ["tool_progress_callback"],
    }
    Settings {
        set_route ["route"],
    }
}

crate::native::inputs::checks! {
    Kwargs {
        has_durable_approvals ["durable_approvals"] truthy,
        has_relay_metadata ["relay_metadata"] truthy,
        has_request_id ["request_id"] truthy,
        has_resume_unanswered_turn ["resume_unanswered_turn"] truthy,
        tool_progress_callback_is_not_null ["tool_progress_callback"] ne => null,
    }
    Options {
        has_confirmed_runtime_lock ["confirmed_runtime_lock"] truthy,
    }
    Settings {
        room_execution_policy_is_not_null ["room_execution_policy"] ne => null,
    }
}
