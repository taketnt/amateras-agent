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
    authorize(sid, op)?;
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
    authorize(sid, op)?;
    let result = store.mutate(
        epoch,
        actor.subject,
        sid,
        request,
        revision,
        &command,
        generation,
        None,
        None,
        prepared.as_ref(),
        None,
        None,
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
