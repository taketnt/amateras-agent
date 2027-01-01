//! Persistent picks run under the owner's claim gate at a turn boundary.
use crate::persistence::authority::runtime::{
    mutation_receipt_key, parse_mutation, DeferredPick, SessionRuntimeRepository,
};
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, &'static str>;
const STORAGE: &str = "storage_unavailable";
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
    let target_first = pick.contains_key("application_id")
        && level
            .as_ref()
            .is_some_and(|r| r["payload"]["effort"] == "persistent");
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
            raw = store
                .replace_deferred_pick(session, &raw, &pick)
                .map_err(|_| STORAGE)?;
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
