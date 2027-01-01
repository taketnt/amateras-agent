//! Cancel the specific live admission under its execution generation fence.
use super::session_bot::{
    check_actor, current_admission, delivery_id, delivery_result, retry_eligible, retry_identity,
    terminal, Actor, Admission, DeliveryAuthority,
};
use super::session_bot_mailbox::{BotResult, Mailbox, CONFLICT, STORAGE};
use serde_json::{json, Value};
pub enum Cancellation {
    Stopping,
    Returned,
    Terminal(Admission),
}
pub trait CancelAuthority: DeliveryAuthority {
    /// Compare session, admission ID and generation atomically before requesting a stop.
    fn cancel_if_current(
        &mut self,
        actor: &Actor<'_>,
        session: &str,
        admission_id: &str,
        generation: u64,
    ) -> BotResult<Cancellation>;
}
pub fn cancel<A: CancelAuthority>(
    store: &Mailbox<'_>,
    host: &mut A,
    actor: &Actor<'_>,
    params: &Value,
    now: f64,
) -> BotResult<Value> {
    check_actor(store, host, actor, params)?;
    if !params.as_object().is_some_and(|m| {
        m.keys()
            .all(|k| matches!(k.as_str(), "id" | "profile" | "author_id"))
    }) {
        return Err("invalid_params");
    }
    let key = delivery_id(params["id"].as_str().ok_or("invalid_params")?)?;
    let old = store.read_receipt(key)?.ok_or("not_found")?;
    let mut r = old.value;
    if !r["admission_id"].is_string() {
        return Err("not_found");
    }
    if r["principal_id"] != actor.subject || r["author"]["id"] != params["author_id"] {
        return Err("permission_denied");
    }
    let session = r["session_id"].as_str().ok_or(CONFLICT)?.to_string();
    host.authorize(actor, &session)?;
    if terminal(&r["status"]) {
        return Ok(json!({"delivery_id":key,"status":"finished","receipt_status":r["status"]}));
    }
    let mut a = current_admission(host, &r)?.ok_or(STORAGE)?;
    let live = a.status != "terminal";
    let first = r["admission_id"] == a.id.as_str();
    if first && !r["retry"]["identity"].is_null() && r["retry"]["refused"].is_null() {
        return Err("unknown_execution");
    }
    let withdraw = first && (live || retry_eligible(&r, &a));
    let mut revision = old.revision;
    if withdraw {
        r["retry"] = json!({"identity":retry_identity(key),"refused":"cancelled"});
        revision = store.write_receipt(&r, revision, now)?.revision;
    }
    let status = if live {
        match host.cancel_if_current(actor, &session, &a.id, a.generation)? {
            Cancellation::Stopping => "stopping",
            Cancellation::Returned => "finished",
            Cancellation::Terminal(done) => {
                if done.id != a.id
                    || done.session_id != session
                    || done.generation != a.generation
                    || done.status != "terminal"
                {
                    return Err("stale_generation");
                }
                a = done;
                if a.outcome.as_deref() == Some("cancelled") {
                    "cancelled"
                } else {
                    "finished"
                }
            }
        }
    } else if withdraw {
        "cancelled"
    } else {
        "finished"
    };
    let updated = delivery_result(&r, &a)?;
    let saved = store.write_receipt(&updated, revision, now)?;
    Ok(json!({"delivery_id":key,"status":status,"receipt_status":saved.value["status"]}))
}

crate::native::inputs::fields! {
    Params {
        id,
        profile,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        admission_id,
        retry || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        outcome,
    }
}

crate::native::inputs::required! {
    Answer {
        execution_generation,
        status,
    }
    Record {
        admission_id,
        principal_id,
        session_id,
        status,
    }
}

crate::native::inputs::assign! {
    Record {
        set_retry ["retry"],
    }
}
