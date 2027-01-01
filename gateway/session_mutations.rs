//! Session mutation dispatch with authorization, replay and revision checks.
use crate::persistence::{
    authority::runtime::{
        parse_mutation, parse_project_membership, MutationOutcome, MutationPreparation,
        PreparedMutation, SessionRuntimeRepository,
    },
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};

pub struct Control<'a> {
    pub profile: &'a str,
    pub subject: &'a str,
    pub capabilities: &'a [&'a str],
}
pub enum MutationResponse {
    Prepared(Value),
    Committed(MutationOutcome),
}
fn refuse(reason: &str) -> PersistenceError {
    AuthorityRefusal::new(reason).into()
}

#[allow(clippy::too_many_arguments)]
pub fn mutate_session(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    actor: &Control<'_>,
    profile: &str,
    sid: &str,
    params: &Value,
    authorize: impl Fn(&str, &str) -> Result<(), PersistenceError>,
    active_project: impl FnOnce(&str) -> bool,
    prepare: impl FnOnce(&str, &Value, &Value) -> Result<Value, &'static str>,
    publish: impl FnOnce(&str, &MutationOutcome),
) -> Result<MutationResponse, PersistenceError> {
    mutate_scoped(
        store,
        epoch,
        actor,
        profile,
        sid,
        params,
        |s, op, _| authorize(s, op),
        active_project,
        prepare,
        publish,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn mutate_scoped(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    actor: &Control<'_>,
    profile: &str,
    sid: &str,
    params: &Value,
    authorize: impl Fn(&str, &str, &[String]) -> Result<(), PersistenceError>,
    active_project: impl FnOnce(&str) -> bool,
    prepare: impl FnOnce(&str, &Value, &Value) -> Result<Value, &'static str>,
    publish: impl FnOnce(&str, &MutationOutcome),
    scope: Option<(&OwnerRule, Option<&str>)>,
) -> Result<MutationResponse, PersistenceError> {
    let invalid = || refuse("invalid_params");
    let obj = params.as_object().ok_or_else(invalid)?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "session_id"
                | "request_id"
                | "expected_revision"
                | "expected_generation"
                | "operation"
                | "payload"
        )
    }) || params["session_id"] != sid
        || sid.trim().is_empty()
    {
        return Err(invalid());
    }
    if actor.profile != profile || profile.trim().is_empty() {
        return Err(refuse("profile_mismatch"));
    }
    let op = params["operation"].as_str().ok_or_else(invalid)?;
    if op == "delete" && scope.is_none() {
        return Err(refuse("runtime_coordination_required"));
    }
    let request = params["request_id"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(invalid)?;
    let revision = params["expected_revision"]
        .as_i64()
        .filter(|n| *n >= 0)
        .ok_or_else(invalid)?;
    let generation = match params.get("expected_generation") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_i64().filter(|n| *n >= 0).ok_or_else(invalid)?),
    };
    let payload = &params["payload"];
    let command = parse_mutation(op, payload)?;
    let policy = matches!(
        op,
        "model" | "reasoning" | "workspace" | "editor_mcp" | "edit_policy"
    );
    if (policy || command.requires_generation()) && generation.is_none() {
        return Err(invalid());
    }
    if actor.subject.trim().is_empty()
        || (op != "import" && !actor.capabilities.contains(&"session:control"))
        || (matches!(op, "import" | "branch") && !actor.capabilities.contains(&"session:create"))
    {
        return Err(refuse("permission_denied"));
    }
    let history = if let MutationCommand::Import(batch) = &command {
        if batch.sessions.is_empty()
            || batch.sessions.len()
                > crate::persistence::housekeeping::maintenance::IMPORT_MAX_SESSIONS
        {
            return Err(invalid());
        }
        let (rows, errors) =
            crate::session_rules::imports::validate_import_payload(&batch.sessions);
        if !errors.is_empty() || rows[0]["session"]["id"] != sid {
            return Err(invalid());
        }
        let session_ids = rows
            .iter()
            .map(|r| {
                r["session"]["id"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(invalid)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Some(HistoryWrite::ImportControl(ImportControl {
            actor: HistoryActor {
                profile_id: profile.into(),
                subject: actor.subject.into(),
                login_label: crate::session_rules::legacy_local::login_label(actor.subject),
                may_create: true,
            },
            session_ids,
        }))
    } else {
        None
    };
    let ids = match &history {
        Some(HistoryWrite::ImportControl(c)) => c.session_ids.as_slice(),
        _ => &[],
    };
    authorize(sid, op, ids)?;
    let replay = store.has_mutation_receipt(actor.subject, sid, request)?;
    if !replay && op == "sidebar" {
        if let Some(v) = payload.get("project_membership") {
            if let Some(project) = parse_project_membership(v)?.project_id() {
                if !active_project(project) {
                    return Err(refuse("invalid_project"));
                }
            }
        }
    }
    let mut prepared = None;
    if policy || op == "compress" || op == "branch" {
        match store.prepare_mutation(
            epoch,
            actor.subject,
            sid,
            request,
            revision,
            &command,
            generation,
            None,
        )? {
            MutationPreparation::MutationOutcome(out) => {
                return Ok(MutationResponse::Committed(out))
            }
            MutationPreparation::LocalSnapshot(snapshot) => {
                let initial = json!({"snapshot":{"receipt":snapshot.receipt,"target":snapshot.target,
                    "target_revision":snapshot.target_revision}});
                let mut done = prepare(op, payload, &initial).map_err(refuse)?;
                if matches!(
                    done["status"].as_str(),
                    Some("preview" | "noop" | "confirmation_required")
                ) {
                    done["session_id"] = json!(sid);
                    done["operation"] = json!(op);
                    return Ok(MutationResponse::Prepared(done));
                }
                if done["snapshot"] != initial["snapshot"] {
                    return Err(refuse("revision_conflict"));
                }
                let mut values = done.as_object().cloned().ok_or_else(invalid)?;
                values.remove("snapshot");
                prepared = Some(PreparedMutation { snapshot, values });
            }
        }
    }
    authorize(sid, op, ids)?;
    let result = store.mutate(
        epoch,
        actor.subject,
        sid,
        request,
        revision,
        &command,
        generation,
        None,
        history.as_ref(),
        prepared.as_ref(),
        scope.and_then(|s| s.1),
        scope.map(|s| s.0),
    )?;
    if !result.replayed {
        publish(op, &result);
    }
    Ok(MutationResponse::Committed(result))
}

pub fn matches_cache_rewrites(value: &str) -> bool {
    matches!(value, "model" | "reset" | "compress")
}

pub fn matches_metadata(value: &str) -> bool {
    matches!(value, "rename" | "archive" | "sidebar")
}

crate::native::inputs::fields! {
    Params {
        expected_generation,
        operation,
        payload,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        previous_target_session_id,
        target_session_id,
    }
}

crate::native::inputs::required! {
    Item {
        session,
    }
    Params {
        expected_revision,
        operation,
        payload,
        request_id,
        session_id,
    }
    Payload {
        project_membership,
    }
    Prepared {
        snapshot,
    }
    Result {
        branched_session_id,
        deleted_ids,
        previous_target_session_id,
        target_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        request_id ["request_id"],
    }
    Payload {
        project_membership ["project_membership"],
    }
    Prepared {
        snapshot ["snapshot"],
    }
    Result {
        effort ["effort"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prepared {
        status,
    }
}

crate::native::inputs::checks! {
    Params {
        expected_generation_is_null ["expected_generation"] eq => null,
        operation_is_compress ["operation"] eq => "compress",
        operation_is_delete ["operation"] eq => "delete",
        operation_is_sidebar ["operation"] eq => "sidebar",
    }
}

use super::{
    session_controls::{denied, invalid, text, AuthorityConnection, ControlResult},
    session_local_mcp::{fingerprint, private_mutation_payload, session_scope, PrivateServers},
};
use crate::persistence::authority::bindings::local_session_id;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Only public discovery results go into the child policy. The transports
/// themselves stay with the host and are installed after the durable commit.
pub struct BranchSelection {
    pub connected: BTreeSet<usize>,
    pub schemas: Vec<Value>,
    pub config_secret_ref: Option<String>,
}

pub trait BranchOwner {
    /// Check current source ownership, admission and the live operation policy.
    fn authorize_branch(&self, actor: &AuthorityConnection, parent: &str) -> ControlResult<()>;
    fn borrowed_servers(&self, _scope: &str) -> ControlResult<Value> {
        Err(AuthorityRefusal::new("launch_credentials_unavailable"))
    }
    /// No discovery runs before the revision, generation and execution checks.
    fn select_branch(
        &self,
        _child: &str,
        _servers: &PrivateServers,
    ) -> ControlResult<BranchSelection> {
        Err(AuthorityRefusal::new("runtime_coordination_required"))
    }
    /// Attach the new route to the runtime and notify viewers exactly once.
    fn branch_committed(&mut self, parent: &str, result: &Value, servers: Option<PrivateServers>);
}

fn editor_manifest(policy: &Value) -> Result<Option<Value>, &'static str> {
    match &policy["editor_mcp_json"] {
        Value::Null => Ok(None),
        Value::String(s) if s.is_empty() => Ok(None),
        Value::String(s) => {
            let data: Value = serde_json::from_str(s).map_err(|_| "storage_unavailable")?;
            if data["scope"].as_str().is_none_or(str::is_empty) {
                return Err("storage_unavailable");
            }
            Ok(Some(data))
        }
        _ => Err("storage_unavailable"),
    }
}

fn child_toolsets(policy: &Value, old: Option<&Value>) -> Result<BTreeSet<String>, &'static str> {
    let mut tools = BTreeSet::new();
    if let Some(list) = policy.get("toolsets") {
        for item in list.as_array().ok_or("storage_unavailable")? {
            tools.insert(item.as_str().ok_or("storage_unavailable")?.to_owned());
        }
    }
    if let Some(manifest) = old {
        if let Some(names) = manifest.get("names") {
            for name in names.as_object().ok_or("storage_unavailable")?.values() {
                tools.remove(&format!(
                    "mcp-{}",
                    name.as_str().ok_or("storage_unavailable")?
                ));
            }
        } else {
            let digest = format!(
                "{:x}",
                Sha256::digest(
                    manifest["scope"]
                        .as_str()
                        .ok_or("storage_unavailable")?
                        .as_bytes()
                )
            );
            let prefix = format!("mcp-editor_{}_", &digest[..20]);
            tools.retain(|s| !s.starts_with(&prefix));
        }
    }
    Ok(tools)
}

fn prepare_branch(
    owner: &impl BranchOwner,
    actor: &AuthorityConnection,
    parent: &str,
    request: &str,
    initial: &Value,
    servers: &mut Option<PrivateServers>,
) -> Result<Value, &'static str> {
    let receipt = &initial["snapshot"]["receipt"];
    if receipt["profile_id"] != actor.profile()
        || receipt["principal_id"] != actor.subject()
        || receipt["session_id"] != parent
    {
        return Err("permission_denied");
    }
    let policy = &receipt["policy"];
    let old = editor_manifest(policy)?;
    if servers.is_none() {
        let Some(data) = old.as_ref() else {
            return Ok(initial.clone());
        };
        let scope = session_scope(actor.profile(), parent);
        if data["scope"] != scope {
            return Err("revision_conflict");
        }
        let list = owner
            .borrowed_servers(&scope)
            .map_err(|_| "launch_credentials_unavailable")?;
        if data["fingerprint"] != fingerprint(&list) {
            return Err("launch_credentials_unavailable");
        }
        *servers = private_mutation_payload("branch", json!({"mcp_servers":list}))
            .map_err(|_| "invalid_params")?
            .1;
    } else if policy["source"] != "acp" {
        return Err("invalid_params");
    }
    let servers = servers.as_ref().ok_or("invalid_params")?;
    let mut tools = child_toolsets(policy, old.as_ref())?;
    // Include the parent so independent forks can safely use the same request id.
    let key = format!(
        "branch:{:x}",
        Sha256::digest(json!([parent, request]).to_string())
    );
    let child = local_session_id(actor.profile(), actor.subject(), &key).0;
    let scope = session_scope(actor.profile(), &child);
    let names = servers.server_names(&scope);
    let selected = owner
        .select_branch(&child, servers)
        .map_err(|e| match e.reason.as_str() {
            "session_busy" => "session_busy",
            "launch_credentials_unavailable" => "launch_credentials_unavailable",
            "invalid_params" => "invalid_params",
            _ => "runtime_coordination_required",
        })?;
    let mut connected = json!({});
    for i in selected.connected {
        let name = names.get(i).ok_or("invalid_params")?;
        tools.insert(format!("mcp-{name}"));
        connected[i.to_string()] = name.clone().into();
    }
    let manifest = (!names.is_empty()).then(|| {
        json!({
            "scope":scope,
            "names":connected,
            "fingerprint":fingerprint(servers.transports()),
            "schemas":selected.schemas
        })
        .to_string()
    });
    Ok(json!({
        "snapshot":initial["snapshot"],
        "request_id":key,
        "child":child,
        "parent_editor_mcp_json":policy["editor_mcp_json"],
        "editor_mcp_json":manifest,
        "toolsets":tools,
        "config_secret_ref":selected.config_secret_ref
    }))
}

/// Canonical session.mutate branch path. Pass only a fingerprint through
/// mutation parsing, idempotency receipts and durable policy preparation.
pub fn branch_session(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    params: &Value,
    owner: &mut impl BranchOwner,
) -> ControlResult {
    let sid = actor.session(params, "session:read")?;
    actor.session(params, "session:control")?;
    actor.authorize("session:create", params)?;
    if profile != actor.profile() {
        return Err(denied());
    }
    if params["operation"] != "branch" {
        return Err(invalid());
    }
    let request = text(&params["request_id"])?;
    let mut p = params.clone();
    let (payload, mut servers) = private_mutation_payload("branch", p["payload"].take())?;
    p["payload"] = payload;
    let control = Control {
        profile,
        subject: actor.subject(),
        capabilities: &["session:control", "session:create"],
    };
    let outcome = mutate_session(
        store,
        epoch,
        &control,
        profile,
        sid,
        &p,
        |s, _| owner.authorize_branch(actor, s).map_err(Into::into),
        |_| false,
        |_, _, initial| prepare_branch(owner, actor, sid, request, initial, &mut servers),
        |_, _| {},
    )
    .map_err(|e| AuthorityRefusal::new(e.refusal_reason().unwrap_or("storage_unavailable")))?;
    let MutationResponse::Committed(result) = outcome else {
        return Err(invalid());
    };
    let reply = Value::Object(result.result);
    if !result.replayed {
        owner.branch_committed(sid, &reply, servers)
    }
    Ok(reply)
}

/// Hosts check their current binding before the write and invalidate cached
/// state only once, after publication of the durable receipt.
pub trait HistoryOwner {
    fn authorize_history(
        &self,
        actor: &AuthorityConnection,
        sid: &str,
        operation: &str,
    ) -> ControlResult<()>;
    fn active_project(&self, project: &str) -> bool;
    fn history_committed(&mut self, sid: &str, outcome: &MutationOutcome);
}

pub fn history_session(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    params: &Value,
    owner: &mut impl HistoryOwner,
) -> ControlResult {
    let sid = actor.session(params, "session:read")?;
    actor.session(params, "session:control")?;
    if actor.profile() != profile {
        return Err(denied());
    }
    if !matches!(
        params["operation"].as_str(),
        Some("rewind" | "sidebar" | "archive" | "rename")
    ) {
        return Err(invalid());
    }
    let control = Control {
        profile,
        subject: actor.subject(),
        capabilities: &["session:control"],
    };
    let outcome = mutate_session(
        store,
        epoch,
        &control,
        profile,
        sid,
        params,
        |s, op| owner.authorize_history(actor, s, op).map_err(Into::into),
        |id| owner.active_project(id),
        |_, _, _| Err("invalid_params"),
        |_, _| {},
    )
    .map_err(|e| match e {
        PersistenceError::AuthorityRefusal(error) => error,
        _ => AuthorityRefusal::new("storage_unavailable"),
    })?;
    let MutationResponse::Committed(result) = outcome else {
        return Err(invalid());
    };
    if !result.replayed {
        owner.history_committed(sid, &result)
    }
    Ok(Value::Object(result.result))
}

use super::session_local_recovery::LocalRoutes;
use crate::{
    agent::compaction::{
        context_accounting::UsageStore,
        prepared_compaction::{forget_saved, PreparedCompaction},
    },
    persistence::authority::runtime::ResetRuntime,
};

/// The host serializes publication with admission for this session. Boundary
/// callbacks must be idempotent: a retry can repair an interrupted projection.
pub trait ResetOwner {
    fn authorize_reset(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()>;
    fn reset_committed(&mut self, sid: &str, result: &Value);
    fn prepared_summary(&self, route: &str) -> Option<&PreparedCompaction>;
    fn summary_store(&mut self, sid: &str) -> ControlResult<&dyn UsageStore>;
    fn end_cached_session(&mut self, route: &str) -> ControlResult<()>;
    fn reset_routes(&mut self) -> ControlResult<&mut LocalRoutes>;
    fn publish_cold_cache(&mut self, sid: &str);
}

fn mutation_error(err: PersistenceError) -> AuthorityRefusal {
    match err {
        PersistenceError::AuthorityRefusal(e) => e,
        other => AuthorityRefusal::new(other.refusal_reason().unwrap_or("storage_unavailable")),
    }
}

pub fn reset_session(
    store: &impl ResetRuntime,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    params: &Value,
    host: &mut impl ResetOwner,
) -> ControlResult {
    let sid = actor.session(params, "session:read")?;
    actor.session(params, "session:control")?;
    if actor.profile() != profile {
        return Err(denied());
    }
    if params["operation"] != "reset" {
        return Err(invalid());
    }
    let control = Control {
        profile,
        subject: actor.subject(),
        capabilities: &["session:control"],
    };
    let outcome = mutate_session(
        store,
        epoch,
        &control,
        profile,
        sid,
        params,
        |s, _| {
            host.authorize_reset(actor, s)?;
            let (_, binding) = store.reset_binding(epoch, profile, actor.subject(), s)?;
            let origin = binding
                .entry
                .get("origin")
                .ok_or_else(|| refuse("storage_unavailable"))?;
            if origin["platform"] != "local"
                || origin["chat_id"] != s
                || origin["user_id"] != actor.subject()
            {
                return Err(refuse("permission_denied"));
            }
            Ok(())
        },
        |_| false,
        |_, _, _| Err("invalid_params"),
        |_, _| {},
    )
    .map_err(mutation_error)?;
    let MutationResponse::Committed(result) = outcome else {
        return Err(invalid());
    };
    let reply = Value::Object(result.result);
    if !result.replayed {
        host.reset_committed(sid, &reply)
    }
    // Never evict a newer agent on delivery of a delayed receipt.
    let (generation, binding) = store
        .reset_binding(epoch, profile, actor.subject(), sid)
        .map_err(mutation_error)?;
    if reply["execution_generation"] != generation
        || reply["target_session_id"] != binding.current_target().0
    {
        return Ok(reply);
    }
    let previous = text(&reply["previous_target_session_id"])?;
    if let Some(prepared) = host.prepared_summary(&binding.route) {
        prepared.discard("user_reset")
    }
    for id in std::iter::once(previous).chain((previous != sid).then_some(sid)) {
        forget_saved(host.summary_store(id)?, id)
            .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
    }
    host.end_cached_session(&binding.route)?;
    host.reset_routes()?.publish_reset(&binding, generation)?;
    host.publish_cold_cache(sid);
    Ok(reply)
}

use crate::persistence::authority::vocabulary::OwnerRule;

/// The shared route index may live outside the session database. Its fence
/// and memory cleanup are retryable, the deletion notification is one-shot.
pub trait DeleteOwner {
    fn authorize_delete(
        &self,
        actor: &AuthorityConnection,
        sid: &str,
        replay: bool,
    ) -> ControlResult<()>;
    fn owner_rule(&self) -> &OwnerRule;
    fn media_root(&self) -> Option<&str>;
    fn deleted(&mut self, ids: &[String]);
    fn retire_live(&mut self, ids: &[String]);
    fn fence_routes(&mut self, ids: &[String]) -> ControlResult<()>;
    fn collect_retired_media(&mut self) -> ControlResult<()>;
}

pub fn delete_session(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    params: &Value,
    host: &mut impl DeleteOwner,
) -> ControlResult {
    let sid = actor.session(params, "session:read")?;
    actor.session(params, "session:control")?;
    if profile != actor.profile() {
        return Err(denied());
    }
    if params["operation"] != "delete" {
        return Err(invalid());
    }
    let subject = actor.subject();
    let request = text(&params["request_id"])?;
    let replay = store
        .has_mutation_receipt(subject, sid, request)
        .map_err(mutation_error)?;
    let control = Control {
        profile,
        subject,
        capabilities: &["session:control"],
    };
    let outcome = mutate_scoped(
        store,
        epoch,
        &control,
        profile,
        sid,
        params,
        |s, _, _| host.authorize_delete(actor, s, replay).map_err(Into::into),
        |_| false,
        |_, _, _| Err("invalid_params"),
        |_, _| {},
        Some((host.owner_rule(), host.media_root())),
    )
    .map_err(mutation_error)?;
    let MutationResponse::Committed(result) = outcome else {
        return Err(invalid());
    };
    let reply = Value::Object(result.result);
    let corrupt = || AuthorityRefusal::new("storage_unavailable");
    let ids = reply["deleted_ids"]
        .as_array()
        .ok_or_else(corrupt)?
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(corrupt)
        })
        .collect::<ControlResult<Vec<_>>>()?;
    if ids.first().is_none_or(|first| first != sid) {
        return Err(corrupt());
    }
    if !result.replayed {
        host.deleted(&ids)
    }
    host.retire_live(&ids);
    host.fence_routes(&ids)?;
    host.collect_retired_media()?;
    Ok(reply)
}

use crate::persistence::authority::runtime::{
    HistoryActor, HistoryWrite, ImportControl, MutationCommand,
};

pub trait ImportOwner {
    fn authorize_import(&self, actor: &AuthorityConnection, ids: &[String]) -> ControlResult<()>;
    fn import_owner_rule(&self) -> &OwnerRule;
    fn import_committed(&mut self, outcome: &MutationOutcome);
}

pub fn import_sessions(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    params: &Value,
    host: &mut impl ImportOwner,
) -> ControlResult {
    actor.authorize("session:read", params)?;
    actor.authorize("session:create", params)?;
    if actor.profile() != profile {
        return Err(AuthorityRefusal::new("profile_mismatch"));
    }
    if params["operation"] != "import" {
        return Err(invalid());
    }
    let sid = params["session_id"].as_str().ok_or_else(invalid)?;
    let control = Control {
        profile,
        subject: actor.subject(),
        capabilities: &["session:create"],
    };

    let response = mutate_scoped(
        store,
        epoch,
        &control,
        profile,
        sid,
        params,
        |_, _, ids| host.authorize_import(actor, ids).map_err(Into::into),
        |_| false,
        |_, _, _| Err("invalid_params"),
        |_, _| {},
        Some((host.import_owner_rule(), None)),
    )
    .map_err(mutation_error)?;
    let MutationResponse::Committed(outcome) = response else {
        return Err(invalid());
    };
    if !outcome.replayed {
        host.import_committed(&outcome);
    }
    Ok(Value::Object(outcome.result))
}

use super::session_mutation_compress::{prepare_compress, CompressRequest};
use crate::persistence::authority::runtime::CompressionRuntime;

/// Providers run outside SQLite's writer lock. The host keeps the engine
/// alive until finish_compression, including after a refused commit.
pub trait CompressionOwner {
    fn authorize_compression(&self, actor: &AuthorityConnection, sid: &str) -> ControlResult<()>;
    fn compression_api_mode(&self, sid: &str) -> &str;
    fn estimate_context(&self, sid: &str, messages: &[Value]) -> usize;
    fn summarize(
        &self,
        sid: &str,
        target: &str,
        history: &[Value],
        request: &CompressRequest,
    ) -> Result<Vec<Value>, &'static str>;
    fn finish_compression(&mut self, sid: &str, committed: Option<&Value>);
    fn refresh_prompt(&mut self, target: &str);
    fn compression_applied(&mut self, sid: &str, result: &Value);
    fn restore_after_compression(&mut self, sid: &str, result: &Value) -> ControlResult<()>;
    fn post_compaction(&mut self, sid: &str, hook: &Value);
}

pub fn compress_session(
    store: &impl CompressionRuntime,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    params: &Value,
    host: &mut impl CompressionOwner,
) -> ControlResult {
    let sid = actor.session(params, "session:read")?;
    actor.session(params, "session:control")?;
    if actor.profile() != profile {
        return Err(denied());
    }
    if params["operation"] != "compress" {
        return Err(invalid());
    }
    let mut ran = false;
    let mut hook = Value::Null;
    let mut read_error = None;
    let control = Control {
        profile,
        subject: actor.subject(),
        capabilities: &["session:control"],
    };
    let response = mutate_session(
        store,
        epoch,
        &control,
        profile,
        sid,
        params,
        |s, _| host.authorize_compression(actor, s).map_err(Into::into),
        |_| false,
        |_, payload, initial| {
            let target = initial["snapshot"]["target"]
                .as_str()
                .ok_or("storage_unavailable")?;
            let (history, token) = store
                .compression_input(epoch, profile, actor.subject(), sid, initial)
                .map_err(|err| {
                    read_error = Some(mutation_error(err));
                    "storage_unavailable"
                })?;
            let mut prepared = prepare_compress(
                payload,
                initial,
                &history,
                host.compression_api_mode(sid),
                |rows| host.estimate_context(sid, rows),
                |head, request| {
                    ran = true;
                    host.summarize(sid, target, head, request)
                },
            )?;
            if prepared["status"].is_null() {
                hook = prepared["post_compaction"].take();
                prepared["transcript_token"] = token.into();
            }
            Ok(prepared)
        },
        |_, _| {},
    );
    let applied = match &response {
        Ok(MutationResponse::Committed(out)) if !out.replayed => {
            Some(Value::Object(out.result.clone()))
        }
        _ => None,
    };
    if ran {
        host.finish_compression(sid, applied.as_ref());
    }
    let outcome = match response.map_err(|err| read_error.unwrap_or_else(|| mutation_error(err)))? {
        MutationResponse::Prepared(report) => return Ok(report),
        MutationResponse::Committed(out) => out,
    };
    let result = Value::Object(outcome.result);
    let corrupt = || AuthorityRefusal::new("storage_unavailable");
    let target = result["target_session_id"].as_str().ok_or_else(corrupt)?;
    let generation = result["execution_generation"]
        .as_i64()
        .ok_or_else(corrupt)?;
    if !outcome.replayed {
        host.refresh_prompt(target)
    }
    let projection = store
        .compression_current(epoch, profile, actor.subject(), sid, target, generation)
        .map_err(mutation_error)
        .and_then(|current| {
            if current {
                if !outcome.replayed {
                    host.compression_applied(sid, &result);
                }
                host.restore_after_compression(sid, &result)?;
            }
            Ok(())
        });
    if !outcome.replayed && !hook.is_null() {
        host.post_compaction(sid, &hook)
    }
    projection?;
    Ok(result)
}
