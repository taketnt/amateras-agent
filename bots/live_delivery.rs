//! Local authority delivery and receipt polling. No discovery, dial or subprocess.
use crate::gateway::{
    session_bot::{self, Actor, DeliveryAuthority},
    session_bot_mailbox::{BotResult, Mailbox},
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const DELIVERY_DIR_NAME: &str = "bot_live_delivery";
pub fn find_canonical_live_owner(
    store: &Mailbox<'_>,
    host: &dyn DeliveryAuthority,
    actor: &Actor<'_>,
) -> BotResult<Value> {
    session_bot::check_actor(store, host, actor, &json!({"profile":actor.profile}))?;
    let session = host.target(actor)?;
    host.authorize(actor, &session)?;
    Ok(json!({"profile_home":store.home(),"session_id":session}))
}
pub fn deliver_to_live_owner(
    store: &Mailbox<'_>,
    host: &mut dyn DeliveryAuthority,
    actor: &Actor<'_>,
    params: &Value,
    now: f64,
) -> BotResult<Value> {
    let owner = find_canonical_live_owner(store, host, actor)?;
    if params["session_id"] != owner["session_id"] {
        return Err("admission_conflict");
    }
    session_bot::deliver(store, host, actor, params, now)
}
pub fn settle_held_delivery(
    store: &Mailbox<'_>,
    host: &dyn DeliveryAuthority,
    actor: &Actor<'_>,
    params: &Value,
    now: f64,
) -> BotResult<Value> {
    session_bot::settle(store, host, actor, params, now)
}
pub fn read_delivery_result(
    store: &Mailbox<'_>,
    key: &str,
    principal: &str,
) -> BotResult<Option<Value>> {
    session_bot::delivery_id(key)?;
    let Some(r) = store.read_receipt(key)? else {
        return Ok(None);
    };
    let mut record = r.value;
    if principal.is_empty() || record["principal_id"] != principal {
        return Err("permission_denied");
    }
    if record["status"] == "canonical" {
        record["status"] = json!("queued");
    }
    Ok(Some(record))
}
pub fn await_delivery(
    store: &Mailbox<'_>,
    key: &str,
    principal: &str,
    timeout: Option<Duration>,
    mut stop: impl FnMut() -> bool,
) -> BotResult<Option<Value>> {
    let start = Instant::now();
    loop {
        let Some(record) = read_delivery_result(store, key, principal)? else {
            return Ok(None);
        };
        let wait = timeout
            .map(|t| t.saturating_sub(start.elapsed()))
            .unwrap_or(Duration::MAX);
        if !matches!(record["status"].as_str(), Some("claimed" | "queued"))
            || wait.is_zero()
            || stop()
        {
            return Ok(Some(record));
        }
        std::thread::sleep(wait.min(Duration::from_millis(500)));
    }
}
pub fn cancel_queued_delivery(
    store: &Mailbox<'_>,
    key: &str,
    owner: &Value,
    now: f64,
) -> BotResult<Option<Value>> {
    session_bot::delivery_id(key)?;
    let Some(r) = store.read_receipt(key)? else {
        return Ok(None);
    };
    if !owner.is_object() || r.value["owner"] != *owner || owner["profile_home"] != store.home() {
        return Err("permission_denied");
    }
    if r.value["status"] != "queued" || r.value.get("admission_id").is_some() {
        return Ok(Some(r.value));
    }
    let mut v = r.value;
    v["status"] = json!("cancelled");
    v["reply"] = json!("");
    v["reason"] = json!("cancelled");
    v["completed_at"] = json!(now);
    Ok(Some(store.write_receipt(&v, r.revision, now)?.value))
}

crate::native::failure::named! {
    PreDialError: ["ValueError", "Exception"],
    MailboxUnusable: ["PermissionError", "OSError", "Exception"],
}

pub const ORDERED_OWNER_KEYS: &[&str] =
    &["profile_home", "session_id", "lease_id", "live_session_id"];

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        admission_id,
        created_at,
        delivery_id,
        id,
        owner,
        status,
    }
}

pub const POLL_SECONDS: f64 = 0.5;

crate::native::inputs::required! {
    Pinned {
        profile_home,
        session_id,
    }
    Record {
        status,
    }
}

crate::native::inputs::checks! {
    Record {
        status_is_canonical ["status"] eq => "canonical",
    }
}
