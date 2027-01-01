//! Keep delayed private notices off the public conversation when no lane survives.
use super::session_contract::{AuthorityRefusal, SessionResult};
use serde_json::{json, Value};
use std::borrow::Cow;
fn user_id(source: &Value) -> Cow<'_, str> {
    match &source["user_id"] {
        Value::String(s) => Cow::Borrowed(s),
        Value::Number(n) if crate::native::json_truthy(&source["user_id"]) => {
            Cow::Owned(n.to_string())
        }
        _ => Cow::Borrowed(""),
    }
}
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
    if private || !crate::native::json_truthy(&event["message_id"]) {
        envelope[MARK] = json!(private)
    }
}
pub fn private_asker<'a>(adapter: &impl ReplyAdapter, event: Option<&'a Value>) -> Cow<'a, str> {
    let Some(e) = event.filter(|e| adapter.reply_is_private(e)) else {
        return Cow::Borrowed("");
    };
    let id = user_id(&e["source"]);
    if id.is_empty() {
        Cow::Borrowed("unknown")
    } else {
        id
    }
}
pub fn resumed_private_turn(route: &Value, asker: &str) -> Option<Value> {
    (!asker.is_empty()).then(||json!({"text":"","source":{"platform":route["platform"],"chat_id":route["chat_id"],"user_id":asker},"_reply_private":true}))
}
pub fn result_asker(payload: &Value) -> Cow<'_, str> {
    let env = &payload["native_text_v1"];
    if env[MARK] == true {
        user_id(&env["source"])
    } else {
        Cow::Borrowed("")
    }
}
pub fn mark_private_result(env: &mut Value, asker: &str) -> SessionResult<()> {
    if !asker.is_empty() {
        if user_id(&env["source"]) != asker {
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
        || crate::native::json_truthy(&event["message_id"])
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

#[test]
fn numeric_asker_is_not_lost_on_resume() {
    let mut env = json!({"private_reply":true,"source":{"user_id":17}});
    assert_eq!(result_asker(&json!({"native_text_v1":env})), "17");
    assert!(mark_private_result(&mut env, "17").is_ok());
    assert!(mark_private_result(&mut env, "18").is_err());
}

#[test]
fn private_notice_never_falls_back_to_public_send() {
    struct Unavailable;
    impl ReplyAdapter for Unavailable {
        type Lane = ();
        type Error = ();
        fn private_capable(&self) -> bool {
            true
        }
        fn reply_is_private(&self, _: &Value) -> bool {
            true
        }
        fn private_reply_lane(&self, event: &Value) -> Option<()> {
            if event["internal"] == true {
                assert_eq!(event["source"]["user_id"], "17");
            } else {
                assert_eq!(event["source"]["user_id"], 17);
            }
            None
        }
        fn send(&self, _: &str, _: &str, _: &Value, _: Option<()>) -> Result<(), ()> {
            panic!("unexpected public notice")
        }
    }
    let event = json!({"source":{"user_id":17}});
    let asker = private_asker(&Unavailable, Some(&event));
    assert_eq!(asker, "17");
    assert!(!send_result_notice(
        &Unavailable,
        &event["source"],
        &asker,
        "chat",
        "notice",
        &Value::Null
    )
    .unwrap());
    let mut env = json!({});
    mark_private(&Unavailable, &event, &mut env);
    let payload = json!({"native_text_v1":env});
    assert!(asked_privately(&Unavailable, &payload));
    assert_eq!(
        bind_later_lane(&Unavailable, &payload, &event)
            .unwrap_err()
            .reason,
        "not_found"
    );
}

crate::native::inputs::fields! {
    Event {
        inherit_channel_pin,
        message_id,
    }
}

crate::native::inputs::required! {
    Envelope {
        event,
        source,
    }
    Payload {
        text,
    }
    Route {
        chat_id,
        platform,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Envelope {
        automation ["automation"],
        moa_turn_v1 ["moa_turn_v1"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Event {
        message_id_or_inherit_channel_pin ["message_id", "inherit_channel_pin"],
    }
}
