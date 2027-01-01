//! Persistent picks run under the owner's claim gate at a turn boundary.
use crate::persistence::authority::runtime::{
    mutation_receipt_key, parse_mutation, DeferredPick, SessionRuntimeRepository,
};
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, &'static str>;
const STORAGE: &str = "storage_unavailable";
fn persistent(entry: &Value) -> bool {
    entry["payload"]["effort"]
        .as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("persistent"))
}
pub fn defer_pick(
    store: &impl SessionRuntimeRepository,
    epoch: i64,
    session: &str,
    pick: &DeferredPick,
    revision: Option<i64>,
    generation: Option<i64>,
) -> Result<Value> {
    let op = pick.operation.as_str();
    parse_mutation(op, &Value::Object(pick.payload.clone())).map_err(|_| "invalid_params")?;
    let (key, digest) = mutation_receipt_key(
        &pick.principal_id,
        session,
        &pick.request_id,
        op,
        &pick.payload,
        revision,
        generation,
    );
    store
        .defer_model_pick(epoch, &key, &digest, session, pick)
        .map(Value::Object)
        .map_err(|_| STORAGE)
}
pub fn reask_on_attach(store: &impl SessionRuntimeRepository, session: &str) -> Result<bool> {
    Ok(store
        .deferred_pick(session)
        .map_err(|_| STORAGE)?
        .is_some_and(|s| s.pick.contains_key("awaiting_confirm")))
}
/// The caller commits with fresh generation and revision checks. None means busy.
pub fn apply_deferred_pick(
    store: &impl SessionRuntimeRepository,
    session: &str,
    reask: bool,
    mut write: impl FnMut(&str, &str, &str, &Value) -> Result<Option<Value>>,
) -> Result<Vec<Value>> {
    let mut updates = vec![];
    let Some(stored) = store.deferred_pick(session).map_err(|_| STORAGE)? else {
        return Ok(updates);
    };
    let mut raw = stored.stored;
    let mut pick = stored.pick;
    let level = pick.get("reasoning").cloned();
    let target_first =
        pick.contains_key("application_id") && level.as_ref().is_some_and(persistent);
    let ops = if target_first {
        ["model", "reasoning"]
    } else {
        ["reasoning", "model"]
    };
    for op in ops {
        let entry = if op == "reasoning" {
            let Some(r) = pick.get("reasoning") else {
                continue;
            };
            if Some(r) != level.as_ref() {
                break;
            }
            r.clone()
        } else {
            if !pick.contains_key("application_id")
                || (!reask && pick.contains_key("awaiting_confirm"))
            {
                break;
            }
            pick.remove("awaiting_confirm");
            Value::Object(pick.clone())
        };
        let principal = entry["principal_id"].as_str().ok_or("invalid_pick")?;
        let app = entry["application_id"].as_str().ok_or("invalid_pick")?;
        let result = if store
            .has_mutation_receipt(principal, session, app)
            .map_err(|_| STORAGE)?
        {
            json!({"status":"replayed"})
        } else {
            let Some(result) = write(principal, app, op, &entry["payload"])? else {
                break;
            };
            result
        };
        if result["status"] == "confirmation_required" {
            let token = result["confirm"].as_str().ok_or("invalid_confirmation")?;
            store
                .mark_deferred_pick_asked(session, &raw, token)
                .map_err(|_| STORAGE)?;
            updates.push(result);
            break;
        }
        let refused = result["status"] == "refused";
        if refused {
            updates.push(result)
        }
        if op == "reasoning" && pick.contains_key("application_id") {
            pick.remove("reasoning");
            let Some(now) = store.deferred_pick(session).map_err(|_| STORAGE)? else {
                break;
            };
            raw = if now.pick == pick {
                now.stored
            } else if now.stored == raw {
                store
                    .replace_deferred_pick(session, &raw, &pick)
                    .map_err(|_| STORAGE)?
            } else {
                break;
            };
        } else if op == "model" && target_first && !refused {
            let Some(rest) = store.deferred_pick(session).map_err(|_| STORAGE)? else {
                break;
            };
            if rest.pick.contains_key("application_id")
                || rest.pick.get("reasoning") != level.as_ref()
            {
                break;
            }
            raw = rest.stored;
            pick = rest.pick;
        } else {
            store
                .forget_deferred_pick(session, &raw)
                .map_err(|_| STORAGE)?;
            break;
        }
    }
    Ok(updates)
}

crate::native::inputs::fields! {
    Params {
        expected_generation,
        expected_revision,
        operation => "model",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        reason,
        status,
    }
}

crate::native::inputs::required! {
    Entry {
        application_id,
        principal_id,
    }
    Params {
        payload,
        request_id,
    }
    Pick {
        payload,
        reasoning,
    }
    Result {
        confirm,
        reason,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Pick {
        application_id ["application_id"],
        awaiting_confirm ["awaiting_confirm"],
        reasoning ["reasoning"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pick {
        reasoning => {},
    }
}

crate::native::inputs::edits! {
    Pick {
        pop_reasoning remove ["reasoning"],
    }
}

crate::native::inputs::assign! {
    Result {
        set_detail ["detail"],
        set_field ["field"],
    }
}

crate::native::inputs::checks! {
    Result {
        status_is_confirmation_required ["status"] eq => "confirmation_required",
        status_is_not_refused ["status"] ne => "refused",
        status_is_refused ["status"] eq => "refused",
    }
}

use super::{
    session_controls::{denied, invalid, AuthorityConnection, ControlResult},
    session_mutation_model::is_model_reset,
    session_mutations::{mutation_error, policy_session, policy_session_inner, PolicyOwner},
    session_policy::profile_target,
};
use crate::persistence::{
    authority::runtime::{DeferredRuntime, PickScope},
    core::errors::AuthorityRefusal,
};

pub fn policy_or_defer(
    store: &impl DeferredRuntime,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    p: &Value,
    host: &mut impl PolicyOwner,
) -> ControlResult {
    let op = p["operation"].as_str().unwrap_or_default();
    match policy_session(store, epoch, profile, actor, p, host) {
        Err(e) if e.reason == "session_busy" && matches!(op, "model" | "reasoning") => {}
        other => return other,
    }
    let sid = actor.session(p, "session:control")?;
    let scope = PickScope {
        epoch,
        profile,
        principal: actor.subject(),
        sid,
    };
    let state = store.pick_state(scope).map_err(mutation_error)?;
    let payload = &p["payload"];
    let shown = if op == "model"
        && is_model_reset(payload).map_err(AuthorityRefusal::new)?
        && state.policy["ignore_user_config"] != true
    {
        Some(
            profile_target(&host.profile_config().map_err(AuthorityRefusal::new)?)
                .0
                .to_owned(),
        )
    } else {
        None
    };
    let pick = DeferredPick {
        operation: op.parse().map_err(|_| invalid())?,
        principal_id: actor.subject().into(),
        request_id: p["request_id"].as_str().ok_or_else(invalid)?.into(),
        payload: parse_mutation(op, payload)?.payload(),
        shown,
    };
    host.authorize_policy(actor, sid, op)?;
    store
        .queue_busy(
            scope,
            p["expected_revision"].as_i64().ok_or_else(invalid)?,
            p["expected_generation"].as_i64().ok_or_else(invalid)?,
            &pick,
        )
        .map(Value::Object)
        .map_err(mutation_error)
}

/// Called under the owner's admission lock. A second step may consume only the
/// original companion, never another viewer's more recent replacement.
pub fn apply_pending(
    store: &impl DeferredRuntime,
    epoch: i64,
    profile: &str,
    actor: &AuthorityConnection,
    sid: &str,
    host: &mut impl PolicyOwner,
    reask: bool,
) -> ControlResult<Vec<Value>> {
    let ref_params = json!({"session_id":sid});
    actor.session(&ref_params, "session:read")?;
    actor.session(&ref_params, "session:control")?;
    if profile != actor.profile() {
        return Err(denied());
    }
    let scope = PickScope {
        epoch,
        profile,
        principal: actor.subject(),
        sid,
    };
    let mut updates = vec![];
    let mut expected = None;
    for _ in 0..2 {
        let state = store.pick_state(scope).map_err(mutation_error)?;
        let Some(slot) = &state.pending else { break };
        if expected.as_ref().is_some_and(|rest| rest != &slot.pick) {
            break;
        }
        let mut rest = slot.pick.clone();
        let model = rest.contains_key("application_id");
        let level = rest.get("reasoning");
        let target_first = model && level.is_some_and(persistent);
        let (op, entry) = if level.is_some() && !target_first {
            ("reasoning", rest.remove("reasoning").unwrap())
        } else {
            if !model {
                return Err(invalid());
            }
            if !reask && rest.contains_key("awaiting_confirm") {
                break;
            }
            rest.retain(|k, _| k == "reasoning");
            ("model", Value::Object(slot.pick.clone()))
        };
        if entry["principal_id"] != actor.subject() {
            return Err(denied());
        }
        let app = entry["application_id"].as_str().ok_or_else(invalid)?;
        // An older owner may have committed the mutation and crashed before
        // clearing its slot. Its receipt used the pre-commit revision.
        if store
            .has_mutation_receipt(actor.subject(), sid, app)
            .map_err(mutation_error)?
        {
            host.authorize_policy(actor, sid, op)?;
            store
                .settle_pick(scope, &state, (!rest.is_empty()).then_some(&rest))
                .map_err(mutation_error)?;
            if rest.is_empty() {
                break;
            }
            expected = Some(rest);
            continue;
        }
        let params = json!({"session_id":sid,"request_id":app,"operation":op,"payload":entry["payload"],"expected_revision":state.revision,"expected_generation":state.generation});
        let mut result = match policy_session_inner(
            store,
            epoch,
            profile,
            actor,
            &params,
            host,
            super::session_mutations::PolicyOrigin::Deferred(&slot.stored),
        ) {
            Ok(v) => v,
            Err(e)
                if matches!(
                    e.reason.as_str(),
                    "session_busy" | "unknown_execution" | "revision_conflict" | "stale_generation"
                ) =>
            {
                break
            }
            Err(e) => return Err(e),
        };
        let ask = result["status"] == "confirmation_required";
        let refused = result["status"] == "refused";
        if ask || refused || result["status"] == "noop" {
            if ask {
                rest = slot.pick.clone();
                rest.insert(
                    "awaiting_confirm".into(),
                    json!(result["confirm"].as_str().ok_or_else(invalid)?),
                );
            } else if refused && target_first {
                rest.clear()
            }
            store
                .settle_pick(scope, &state, (!rest.is_empty()).then_some(&rest))
                .map_err(mutation_error)?;
            if ask || refused {
                if op == "model" {
                    let cfg: Value =
                        serde_json::from_str(state.policy["config_json"].as_str().unwrap_or(""))
                            .unwrap_or_default();
                    if ask {
                        result["payload"] = entry["payload"].clone();
                        result["committed_model"] = state.policy["model"].clone()
                    } else {
                        result["target_model"] = entry["payload"]["model"].clone();
                        result["model"] = state.policy["model"].clone()
                    }
                    if let Some(provider) =
                        cfg["model"]["provider"].as_str().filter(|p| !p.is_empty())
                    {
                        result[if ask {
                            "committed_provider"
                        } else {
                            "provider"
                        }] = json!(provider)
                    }
                }
                host.policy_updated(sid, &result);
                updates.push(result);
                if ask {
                    break;
                }
            }
        }
        if rest.is_empty() {
            break;
        }
        expected = Some(rest);
    }
    Ok(updates)
}
