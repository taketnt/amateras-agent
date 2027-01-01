//! Peer Bot Chat admission through the served profile's authority.
//! Authentication and idempotent delivery belong to that authority.
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub type Failure = (u16, &'static str);
const UNAVAILABLE: Failure = (503, "bot_chat_authority_unavailable");
pub const BOT_CHAT_TITLE: &str = "Bot Chat";
pub const PEER_SUBJECT: &str = "api-peer";
pub trait BotChatAuthority {
    fn profile(&self) -> &str;
    fn admission_open(&self) -> bool;
    fn create_bot_chat(&mut self, actor: &Value) -> Result<Option<Value>, Failure>;
    fn get_by_title(&self, title: &str) -> Result<Option<Value>, Failure>;
    fn conversation_ids(&self, session: &str) -> Result<Vec<String>, Failure>;
    /// Resolve the current head only if the given member belongs to this
    /// profile's Bot Chat and the authenticated peer may submit to it.
    fn resolve_tip(&self, root: &str, member: &str) -> Result<Option<Value>, Failure>;
    fn displaceable(&self, tip: &Value) -> bool;
    fn next_delivery_id(&mut self) -> Result<String, Failure>;
    fn deliver(&mut self, actor: &Value, params: &Value) -> Result<Value, Failure>;
    /// Atomically read the live receipt and retry/publication state, waiting
    /// at most the supplied interval. This operation never dispatches work.
    fn wait_receipt(&self, record: &Value, timeout: Duration) -> Result<ReceiptSnapshot, Failure>;
}
pub struct ReceiptSnapshot {
    pub fields: Value,
    pub interim: bool,
    pub owner_published: bool,
    pub retry_pending: bool,
}
fn actor(subject: &str, profile: &str, create: bool) -> Value {
    let mut scopes = vec!["session:read", "session:submit"];
    if create {
        scopes.push("session:create")
    }
    json!({"subject":subject,"profile_id":profile,"scopes":scopes,"origin":"api-peer-dm"})
}
fn check(authority: &impl BotChatAuthority, authorized: bool) -> Result<(), Failure> {
    if !authorized {
        return Err((401, "invalid_api_key"));
    }
    if authority.profile().trim().is_empty() || !authority.admission_open() {
        return Err(UNAVAILABLE);
    }
    Ok(())
}
pub fn create_peer_bot_chat(
    authority: &mut impl BotChatAuthority,
    body: &Value,
    authorized: bool,
) -> Result<Option<Value>, Failure> {
    if body["title"].as_str().map(str::trim) != Some(BOT_CHAT_TITLE)
        || ["id", "session_id"]
            .iter()
            .any(|&k| !body[k].is_null() && body[k] != "")
    {
        return Ok(None);
    }
    check(authority, authorized)?;
    if !body
        .as_object()
        .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "title" | "source")))
    {
        return Err((400, "bot_chat_parameters_unsupported"));
    }
    let peer = actor(PEER_SUBJECT, authority.profile(), true);
    let Some(row) = authority.create_bot_chat(&peer)? else {
        return Ok(None);
    };
    Ok(Some(json!({"object":"hermes.session","session":row})))
}
fn row_id(row: &Value) -> Option<&str> {
    row["id"]
        .as_str()
        .or_else(|| row["session_id"].as_str())
        .filter(|s| !s.trim().is_empty())
}
pub fn reset_local_title_owner(
    authority: &impl BotChatAuthority,
    title: &str,
    include_hidden: bool,
    source: Option<&str>,
) -> Result<Vec<Value>, Failure> {
    if title.is_empty() {
        return Ok(vec![]);
    }
    let Some(row) = authority.get_by_title(title)? else {
        return Ok(vec![]);
    };
    if row["end_reason"] != "session_reset"
        || row["archived"] == true
        || (row["hidden"] == true && !include_hidden)
        || source.is_some_and(|s| !s.is_empty() && row["source"] != s)
    {
        return Ok(vec![]);
    }
    let id = row_id(&row).ok_or(UNAVAILABLE)?;
    let lineage = authority.conversation_ids(id)?;
    if lineage.len() > 1 && lineage.iter().any(|k| k == id) {
        Ok(vec![row])
    } else {
        Ok(vec![])
    }
}
pub fn bot_chat_tip(
    authority: &impl BotChatAuthority,
    session_id: &str,
) -> Result<Option<Value>, Failure> {
    if session_id.trim().is_empty() {
        return Ok(None);
    }
    let Some(row) = authority.get_by_title(BOT_CHAT_TITLE)? else {
        return Ok(None);
    };
    let tip = authority.resolve_tip(row_id(&row).ok_or(UNAVAILABLE)?, session_id)?;
    if let Some(row) = &tip {
        if row_id(row).is_none()
            || row
                .get("profile_id")
                .is_some_and(|v| v != authority.profile())
        {
            return Err((403, "bot_chat_not_local"));
        }
    }
    Ok(tip)
}
pub fn admit_peer_turn(
    authority: &mut impl BotChatAuthority,
    session_id: &str,
    message: &str,
    author: Option<&Value>,
    authorized: bool,
) -> Result<Option<Value>, Failure> {
    check(authority, authorized)?;
    if message.trim().is_empty() || author.is_some_and(|a| !a.is_object()) {
        return Err((400, "invalid_bot_chat_message"));
    }
    let Some(tip) = bot_chat_tip(authority, session_id)? else {
        return Ok(None);
    };
    let create = authority.displaceable(&tip);
    let subject = if create {
        PEER_SUBJECT
    } else {
        tip["user_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or((403, "bot_chat_not_local"))?
    };
    let peer = actor(subject, authority.profile(), create);
    let delivery = authority.next_delivery_id()?;
    if delivery.trim().is_empty() {
        return Err(UNAVAILABLE);
    }
    let mut params = json!({"id":delivery,"profile":authority.profile(),"message":message,"session_id":row_id(&tip).ok_or(UNAVAILABLE)?});
    if let Some(author) = author {
        params["author"] = author.clone()
    }
    let record = authority.deliver(&peer, &params)?;
    if record["delivery_id"] != delivery.as_str() {
        return Err((503, "bot_chat_delivery_unconfirmed"));
    }
    Ok(Some(record))
}
fn pending(record: &Value) -> bool {
    matches!(record["status"].as_str(), Some("queued" | "claimed"))
}
pub fn await_peer_receipt(
    authority: &impl BotChatAuthority,
    record: &Value,
    timeout: Duration,
    mut should_stop: impl FnMut() -> bool,
) -> Result<Value, Failure> {
    if !pending(record) {
        return Ok(record.clone());
    }
    let start = Instant::now();
    let mut current = record.clone();
    let mut tick = Duration::from_millis(50);
    loop {
        if should_stop() {
            return Ok(current);
        }
        let remaining = timeout.saturating_sub(start.elapsed());
        let snapshot = authority.wait_receipt(record, tick.min(remaining))?;
        let fields = snapshot.fields.as_object().ok_or(UNAVAILABLE)?;
        if fields
            .get("delivery_id")
            .is_some_and(|v| v != &record["delivery_id"])
        {
            return Err((403, "delivery_mismatch"));
        }
        current
            .as_object_mut()
            .ok_or(UNAVAILABLE)?
            .extend(fields.clone());
        if snapshot.interim || snapshot.retry_pending {
            current["status"] = json!("claimed")
        }
        if (!pending(&current) && snapshot.owner_published) || start.elapsed() >= timeout {
            return Ok(current);
        }
        tick = Duration::from_millis(if snapshot.interim { 50 } else { 500 });
        std::thread::sleep(Duration::from_millis(5).min(timeout.saturating_sub(start.elapsed())));
    }
}

crate::native::inputs::fields! {
    Body {
        id,
        session_id,
        title || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        admission_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        retry_admission_id,
    }
}

crate::native::inputs::required! {
    Current {
        status,
    }
    Record {
        admission_id,
        delivery_id,
        status,
    }
    Tip {
        id,
        user_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Body {
        id_or_session_id ["id", "session_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Tip {
        chat_id || "",
    }
}

crate::native::inputs::assign! {
    Current {
        set_status ["status"] => "claimed",
    }
}

crate::native::inputs::checks! {
    Body {
        has_id ["id"] truthy,
        has_session_id ["session_id"] truthy,
    }
    Current {
        has_retry_admission_id ["retry_admission_id"] truthy,
    }
}

crate::native::inputs::normalized! {
    Body {
        title_strip ["title"] trim true true => "",
    }
}
