//! Keep delayed private notices off the public conversation when no lane survives.
use super::session_contract::{AuthorityRefusal, SessionResult};
use serde_json::{json, Value};
const MARK: &str = "private_reply";
pub trait ReplyAdapter {
    type Lane;
    type Error;
    fn private_capable(&self) -> bool;
    fn reply_is_private(&self, event: &Value) -> bool;
    fn queued_text_is_private(&self, _text: &str) -> bool {
        true
    }
    fn private_reply_lane(&self, event: &Value) -> Option<Self::Lane>;
    fn send(
        &self,
        chat: &str,
        text: &str,
        metadata: &Value,
        private: Option<Self::Lane>,
    ) -> Result<(), Self::Error>;
}
pub fn mark_private(adapter: &impl ReplyAdapter, event: &Value, envelope: &mut Value) {
    if !adapter.private_capable() {
        return;
    }
    let private = adapter.reply_is_private(event);
    if private || event["message_id"].as_str().is_none_or(str::is_empty) {
        envelope[MARK] = json!(private)
    }
}
pub fn private_asker<'a>(adapter: &impl ReplyAdapter, event: Option<&'a Value>) -> &'a str {
    let Some(e) = event.filter(|e| adapter.reply_is_private(e)) else {
        return "";
    };
    e["source"]["user_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
}
pub fn resumed_private_turn(route: &Value, asker: &str) -> Option<Value> {
    (!asker.is_empty()).then(||json!({"text":"","source":{"platform":route["platform"],"chat_id":route["chat_id"],"user_id":asker},"_reply_private":true}))
}
pub fn result_asker(payload: &Value) -> &str {
    let env = &payload["native_text_v1"];
    if env[MARK] == true {
        env["source"]["user_id"].as_str().unwrap_or("")
    } else {
        ""
    }
}
pub fn mark_private_result(env: &mut Value, asker: &str) -> SessionResult<()> {
    if !asker.is_empty() {
        if env["source"]["user_id"] != asker {
            return Err(AuthorityRefusal::new("not_found"));
        }
        env[MARK] = json!(true)
    }
    Ok(())
}
pub fn send_result_notice<A: ReplyAdapter>(
    adapter: &A,
    source: &Value,
    asker: &str,
    chat: &str,
    text: &str,
    metadata: &Value,
) -> Result<bool, A::Error> {
    let lane = if asker.is_empty() {
        None
    } else {
        let mut event = json!({"text":"","source":source,"internal":true});
        event["source"]["user_id"] = json!(asker);
        let Some(lane) = adapter.private_reply_lane(&event) else {
            return Ok(false);
        };
        Some(lane)
    };
    adapter.send(chat, text, metadata, lane)?;
    Ok(true)
}
pub fn asked_privately(adapter: &impl ReplyAdapter, payload: &Value) -> bool {
    let env = &payload["native_text_v1"];
    if !env.is_object() || !adapter.private_capable() {
        return false;
    }
    if let Some(v) = env.get(MARK) {
        return v == true;
    }
    let event = &env["event"];
    if env.get("automation").is_some()
        || event["message_id"].as_str().is_some_and(|s| !s.is_empty())
        || event["inherit_channel_pin"] == true
    {
        return false;
    }
    env.get("moa_turn_v1").is_some()
        || adapter.queued_text_is_private(payload["text"].as_str().unwrap_or_default())
}
pub fn bind_later_lane<A: ReplyAdapter>(
    adapter: &A,
    payload: &Value,
    event: &Value,
) -> SessionResult<Option<A::Lane>> {
    if !asked_privately(adapter, payload) {
        return Ok(None);
    }
    adapter
        .private_reply_lane(event)
        .map(Some)
        .ok_or_else(|| AuthorityRefusal::new("not_found"))
}
