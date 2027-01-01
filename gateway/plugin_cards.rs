//! Display-only plugin cards. The prompt contains an opaque reference and no card data.
use super::{
    plugin_messages::PostTarget,
    run_plugin_injection::AutomationSink,
    session_completion_notes::{should_note, Live},
};
use crate::persistence::authority::admissions::AdmissionRepository;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub const DISPLAY_KIND: &str = "plugin_card";
pub const PRODUCER: &str = "plugin-card";
pub const TEXT_MAX: usize = 2000;
pub const ATTRS_MAX_KEYS: usize = 16;
pub const ATTRS_MAX_CHARS: usize = 2048;
pub const RATE_LIMIT: (usize, Duration) = (6, Duration::from_secs(60));
fn fields(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
}
fn id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn plugin_id_valid(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/@:-".contains(&b))
}
fn directive(v: &Value) -> Option<Value> {
    if !fields(v, &["name", "attrs"]) {
        return None;
    }
    let name = v["name"].as_str()?;
    if !(1..=64).contains(&name.len())
        || !name.as_bytes()[0].is_ascii_lowercase()
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return None;
    }
    let attrs = v.get("attrs").cloned().unwrap_or_else(|| json!({}));
    let map = attrs.as_object()?;
    if map.len() > ATTRS_MAX_KEYS
        || map
            .iter()
            .any(|(k, v)| !id(k) || !k.as_bytes()[0].is_ascii_lowercase() || !v.is_string())
    {
        return None;
    }
    let separators = map.len() + map.len().saturating_sub(1);
    if attrs.to_string().chars().count() + separators > ATTRS_MAX_CHARS {
        return None;
    }
    Some(json!({"name":name,"attrs":attrs}))
}
pub fn card_descriptor(raw: &Value) -> Option<Value> {
    if !fields(raw, &["plugin_id", "card_id", "directive"]) {
        return None;
    }
    let plugin = raw["plugin_id"].as_str().filter(|v| plugin_id_valid(v))?;
    let card = raw["card_id"].as_str().filter(|v| id(v))?;
    let mut out = json!({"plugin_id":plugin,"card_id":card});
    if !raw["directive"].is_null() {
        out["directive"] = directive(&raw["directive"])?
    }
    Some(out)
}
pub fn validate(
    card: &Value,
    plugin_id: &str,
    generated_id: impl FnOnce() -> String,
) -> Result<Value, &'static str> {
    if !fields(card, &["id", "text", "directive"]) {
        return Err("a card is a mapping of text, directive and id");
    }
    let text = card["text"]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.chars().count() <= TEXT_MAX)
        .ok_or("text must be 1 to 2000 characters")?;
    let id = match &card["id"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        v if v.is_null() || v == "" => generated_id(),
        _ => return Err("id or directive is malformed"),
    };
    let mut normalized =
        card_descriptor(&json!({"plugin_id":plugin_id,"card_id":id,"directive":card["directive"]}))
            .ok_or("id or directive is malformed")?;
    normalized["text"] = json!(text);
    Ok(normalized)
}
pub fn model_line(plugin: &str, card: &str) -> String {
    let encoded = json!([plugin, card]).to_string();
    let digest = format!("{:x}", Sha256::digest(encoded.as_bytes()));
    format!("[{plugin} posted a card {}]", &digest[..16])
}
pub fn legacy_model_line(plugin: &str, card: &str) -> String {
    format!("[{plugin} posted a card {card}]")
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Created,
    Duplicate,
    Conflict,
    NoConversation,
    Refused,
}
pub struct CardRequest<'a> {
    pub session: &'a str,
    pub route: &'a str,
    pub principal: &'a str,
    pub request: &'a str,
    pub payload: &'a Value,
    /// Existing-only admissions must never insert a new row, including on legacy replay.
    pub existing_only: bool,
}
/// The host performs the ordered admission under the same profile, epoch and route lock.
pub trait CardSink: AutomationSink {
    fn logical_owner(&self, session_id: &str) -> Option<String>;
    fn admit_card(&mut self, request: CardRequest<'_>) -> Admission;
}
type Window = Arc<Mutex<VecDeque<Instant>>>;
#[derive(Default)]
pub struct CardPosts(Mutex<HashMap<(String, String, std::path::PathBuf), Window>>);
fn err(code: &str) -> Value {
    json!({"ok":false,"error":code})
}
impl CardPosts {
    pub fn post(
        &self,
        target: &PostTarget,
        card: &Value,
        owner: &str,
        repo: &impl AdmissionRepository,
        sink: &mut impl CardSink,
        generated_id: impl FnOnce() -> String,
    ) -> Value {
        let plugin = &target.plugin;
        let mut normalized = match validate(card, plugin, generated_id) {
            Ok(v) => v,
            Err(e) => return json!({"ok":false,"error":"invalid_card","detail":e}),
        };
        if owner.is_empty()
            || sink.logical_owner(&target.sid).as_deref() != Some(owner)
            || sink
                .authorize_plugin(&target.home, plugin, &target.sid)
                .is_err()
        {
            return err("no_conversation");
        }
        if !target.private {
            return err("group_not_allowed");
        }
        let id = normalized["card_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let key = &target.key;
        let principal = format!("automation:{key}");
        let identity = json!([PRODUCER, key, format!("{plugin}:{id}")]).to_string();
        let Some(text) = normalized.as_object_mut().and_then(|m| m.remove("text")) else {
            return err("invalid_card");
        };
        let metadata = json!({"identity":identity,"display_kind":DISPLAY_KIND,"display_text":text,"plugin_card":normalized});
        let mut payload = json!({"text":model_line(plugin,&id)});
        if target.platform == "local" {
            payload["local_automation_v1"] = metadata
        } else {
            payload["native_text_v1"] = json!({"automation":metadata})
        }
        if !should_note(&mut Live::default(), &json!({"payload":payload})) {
            return err("refused");
        }
        let window = {
            let Ok(mut windows) = self.0.lock() else {
                return err("refused");
            };
            windows
                .entry((plugin.clone(), key.clone(), target.home.clone()))
                .or_default()
                .clone()
        };
        let Ok(mut stamps) = window.lock() else {
            return err("refused");
        };
        let now = Instant::now();
        while stamps
            .front()
            .is_some_and(|stamp| now.saturating_duration_since(*stamp) > RATE_LIMIT.1)
        {
            stamps.pop_front();
        }
        let limited = stamps.len() >= RATE_LIMIT.0;
        if limited {
            match repo.find(&principal, owner, &identity) {
                Ok(Some(_)) => {}
                Ok(None) => return err("rate_limited"),
                Err(_) => return err("refused"),
            }
        }
        let mut admit = |payload: &Value, existing_only: bool| {
            sink.admit_card(CardRequest {
                session: owner,
                route: key,
                principal: &principal,
                request: &identity,
                payload,
                existing_only,
            })
        };
        let mut outcome = admit(&payload, limited);
        if outcome == Admission::Conflict {
            payload["text"] = json!(legacy_model_line(plugin, &id));
            outcome = admit(&payload, true);
            if outcome == Admission::Created {
                return err("refused");
            }
        }
        let status = match outcome {
            Admission::Created if !limited => {
                stamps.push_back(Instant::now());
                "queued"
            }
            Admission::Duplicate => "duplicate",
            Admission::Conflict => return err("card_conflict"),
            Admission::NoConversation => return err("no_conversation"),
            _ => return err("refused"),
        };
        json!({"ok":true,"card_id":id,"status":status})
    }
}

crate::native::patterns::compiled!(ID_PATTERN, r#"\A(?:[A-Za-z0-9_-]{1,64})\z"#);

crate::native::patterns::compiled!(
    PLUGIN_ID_PATTERN,
    r#"\A(?:[A-Za-z0-9][A-Za-z0-9._/@:-]{0,127})\z"#
);

crate::native::patterns::compiled!(NAME_PATTERN, r#"\A(?:[a-z][a-z0-9-]{0,63})\z"#);

crate::native::patterns::compiled!(ATTR_PATTERN, r#"\A(?:[a-z][A-Za-z0-9_-]{0,63})\z"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        attrs => {},
        card_id,
        directive,
        name,
        plugin_id,
    }
}

crate::native::inputs::required! {
    Card {
        directive,
    }
    Normalized {
        card_id,
        text,
    }
    Raw {
        directive,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Card {
        directive,
        id,
        text,
    }
}

crate::native::inputs::assign! {
    Out {
        set_directive ["directive"],
    }
}

crate::native::inputs::checks! {
    Raw {
        directive_is_not_null ["directive"] ne => null,
    }
}
