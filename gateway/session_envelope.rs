//! Native admission snapshots for supported adapters. Persist only approved source fields.
use super::{
    platform_registry::core_ships_platform,
    session_contract::{AuthorityRefusal, SessionResult},
};
use crate::cron::jobs_time::{now_epoch, parse_aware, utc_iso};
use serde_json::{json, Value};
use std::path::Path;
const FIELDS: [&str; 10] = [
    "user_id",
    "user_name",
    "message_id",
    "platform_update_id",
    "reply_to_message_id",
    "reply_to_text",
    "reply_to_author_id",
    "reply_to_author_name",
    "reply_to_is_own_message",
    "allow_gateway_control",
];
const CONTEXT: [&str; 6] = [
    "auto_skill",
    "channel_prompt",
    "channel_context",
    "reply_expected",
    "reply_anchor_override",
    "edit_revision",
];
const MEDIA: [&str; 4] = [
    "media_urls",
    "media_types",
    "media_text_inlined",
    "media_filenames",
];
const VOICE: [&str; 2] = ["voice_consult", "voice_text_mirror"];
pub struct Binding {
    pub source: Value,
    pub route: String,
    pub adapter: String,
    pub session_id: Option<String>,
    pub fresh_roles: bool,
    pub multiplex: bool,
    pub private_reply: Option<bool>,
}
pub trait NativeHost {
    /// A preset requires explicit per-turn authorization even on restore.
    fn allow_moa_preset(&self, _event: &Value, _preset: &str) -> bool {
        false
    }
    fn capture_provenance(&self, event: &Value) -> SessionResult<Value>;
    /// Verify sender, profile, role freshness, private lane, command classification and source round-trip.
    /// Returned source is a credential-free projection that resolves to the same adapter.
    fn authorize(
        &self,
        event: &Value,
        provenance: &Value,
        restoring: bool,
    ) -> SessionResult<Binding>;
    /// Resolve an available source against the live session store.
    fn route(&self, source: &Value) -> SessionResult<String>;
    /// Capture only from the adapter's trusted directory, with lease cleanup on failure.
    fn capture_media(&self, urls: &[Value]) -> SessionResult<Vec<Value>>;
    fn restore_media(&self, records: &[Value]) -> SessionResult<Vec<Value>>;
}
fn bad(field: &str) -> AuthorityRefusal {
    AuthorityRefusal::with_context("invalid_params", Some(field), None)
}
fn list<'a>(v: &'a Value, key: &str) -> SessionResult<&'a [Value]> {
    if v[key].is_null() {
        return Ok(&[]);
    }
    v[key].as_array().map(Vec::as_slice).ok_or_else(|| bad(key))
}
fn validate_media(e: &Value) -> SessionResult<()> {
    let n = list(e, "media_urls")?.len();
    for k in MEDIA {
        let a = list(e, k)?;
        if (!a.is_empty() && a.len() != n)
            || a.iter().any(|v| {
                if k == "media_text_inlined" {
                    !v.is_boolean() && !v.is_null()
                } else {
                    !v.is_string()
                }
            })
        {
            return Err(bad(k));
        }
    }
    Ok(())
}
fn adapter_event(e: &Value) -> SessionResult<Value> {
    validate_media(e)?;
    let mut out = e.clone();
    let mut text = e["text"].as_str().ok_or_else(|| bad("text"))?.to_owned();
    let mut keep = Vec::new();
    for (i, url) in list(e, "media_urls")?.iter().enumerate() {
        if Path::new(url.as_str().unwrap_or_default()).is_absolute() {
            keep.push(i)
        } else {
            if !text.is_empty() {
                text.push('\n')
            }
            let kind = e["media_types"][i].as_str().unwrap_or("file");
            text.push_str(&format!(
                "[The user sent an attachment ({kind}) that could not be retrieved.]"
            ));
        }
    }
    out["text"] = json!(text);
    for k in MEDIA {
        let a = list(e, k)?;
        out[k] = Value::Array(keep.iter().filter_map(|&i| a.get(i).cloned()).collect());
    }
    Ok(out)
}
fn validate(
    host: &impl NativeHost,
    e: &Value,
    p: &Value,
    restoring: bool,
) -> SessionResult<Binding> {
    let s = &e["source"];
    if !s["platform"].as_str().is_some_and(core_ships_platform) {
        return Err(bad("source"));
    }
    if !p.is_null() && !p.is_object() {
        return Err(bad("provenance"));
    }
    if e["text"]
        .as_str()
        .is_none_or(|t| t.trim_start().starts_with('/'))
    {
        return Err(bad("text"));
    }
    if !matches!(
        e["message_type"].as_str(),
        Some("text" | "photo" | "audio" | "video" | "document" | "voice" | "sticker" | "location")
    ) {
        return Err(bad("message_type"));
    }
    for k in ["internal", "prompt_response", "command"] {
        if !e[k].is_null() && e[k] != false {
            return Err(bad(k));
        }
    }
    if !e["metadata"].is_null() && e["metadata"].as_object().is_none_or(|o| !o.is_empty()) {
        return Err(bad("metadata"));
    }
    for k in ["channel_prompt", "channel_context", "reply_anchor_override"] {
        if !e[k].is_null() && !e[k].is_string() {
            return Err(bad(k));
        }
    }
    for k in [
        "reply_expected",
        "voice_consult",
        "voice_text_mirror",
        "inherit_channel_pin",
        "allow_gateway_control",
    ] {
        if !e[k].is_null() && !e[k].is_boolean() {
            return Err(bad(k));
        }
    }
    let skill = &e["auto_skill"];
    if !skill.is_null()
        && !skill.is_string()
        && skill
            .as_array()
            .is_none_or(|a| a.iter().any(|t| !t.is_string()))
    {
        return Err(bad("auto_skill"));
    }
    validate_media(e)?;
    if s["profile_route_rejected"] == true
        || (s["delivered_via_upstream_relay"] == true && p.get("relay").is_none())
        || (!s["_authorization_profile_home"].is_null() && p.is_null())
    {
        return Err(bad("provenance"));
    }
    let b = host.authorize(e, p, restoring)?;
    if b.adapter.is_empty()
        || b.route.is_empty()
        || b.source["platform"] != s["platform"]
        || host.route(&b.source)? != b.route
    {
        return Err(AuthorityRefusal::new("not_found"));
    }
    if (s["role_authorized"] == true && !b.fresh_roles) || (b.multiplex && p.is_null()) {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    Ok(b)
}
pub fn snapshot_native(host: &impl NativeHost, event: &Value) -> SessionResult<Value> {
    let p = host.capture_provenance(event)?;
    let e = adapter_event(event)?;
    let b = validate(host, &e, &p, false)?;
    if let Some(preset) = e.get("_moa_preset") {
        if !preset.as_str().is_some_and(|name| {
            name.trim() == name && !name.is_empty() && host.allow_moa_preset(&e, name)
        }) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
    }
    let stamp = e["timestamp"]
        .as_str()
        .filter(|s| parse_aware(s).is_some())
        .ok_or_else(|| bad("timestamp"))?;
    let mut fields = json!({});
    for k in FIELDS {
        fields[k] = e[k].clone();
    }
    for k in CONTEXT {
        if !e[k].is_null() {
            fields[k] = e[k].clone();
        }
    }
    for k in VOICE {
        if e[k] == true {
            fields[k] = json!(true);
        }
    }
    if e["inherit_channel_pin"] == true {
        fields["inherit_channel_pin"] = json!(true);
        if !e["_goal_round"].is_null() {
            fields["_goal_round"] = e["_goal_round"].clone();
        }
    }
    let mut env = json!({"source":b.source,"route":b.route,"timestamp":stamp,"event":fields});
    if let Some(private) = b.private_reply {
        env["private_reply"] = json!(private);
    }
    if e["source"]["role_authorized"] == true {
        env["reauthorize"] = json!("roles");
    }
    if !p.is_null() {
        env["provenance"] = p;
    }
    if e["message_type"] != "text" {
        env["message_type"] = e["message_type"].clone();
    }
    let urls = list(&e, "media_urls")?;
    if !urls.is_empty() {
        let records = host.capture_media(urls)?;
        if records.len() != urls.len() {
            return Err(bad("media"));
        }
        env["media"] = Value::Array(records);
        for k in &MEDIA[1..] {
            env["event"][*k] = e[*k].clone();
        }
    }
    super::session_moa_turn::stamp_moa_turn(&e, &mut env)?;
    Ok(json!({"text":e["text"],"native_text_v1":env}))
}
pub use self::snapshot_native as prepare_native;
pub fn restore_native_source(payload: &Value) -> SessionResult<Value> {
    let env = &payload["native_text_v1"];
    let mut source = env["source"].clone();
    if !source.is_object() {
        return Err(bad("source"));
    }
    if !env["reauthorize"].is_null() && env["reauthorize"] != "roles" {
        return Err(bad("reauthorize"));
    }
    source["role_authorized"] =
        json!(env["reauthorize"] == "roles" || source["role_authorized"] == true);
    Ok(source)
}
pub fn restore_native(
    host: &impl NativeHost,
    payload: &Value,
    session_id: &str,
    available_source: &Value,
    adapter: &str,
) -> SessionResult<Value> {
    let env = &payload["native_text_v1"];
    if ["automation", "webhook_delivery"]
        .iter()
        .any(|k| env.get(*k).is_some())
    {
        return Err(bad("native_text_v1"));
    }
    let source = restore_native_source(payload)?;
    let stamp = env["timestamp"]
        .as_str()
        .and_then(parse_aware)
        .ok_or_else(|| bad("timestamp"))?;
    let mut e = env["event"].clone();
    let fields = e.as_object().ok_or_else(|| bad("event"))?;
    if fields.keys().any(|k| {
        let k = k.as_str();
        !FIELDS.contains(&k)
            && !CONTEXT.contains(&k)
            && !VOICE.contains(&k)
            && !MEDIA[1..].contains(&k)
            && !matches!(k, "inherit_channel_pin" | "_goal_round")
    }) {
        return Err(bad("event"));
    }
    e["text"] = payload["text"].clone();
    e["source"] = source;
    e["timestamp"] = if stamp == 0.0 {
        json!(utc_iso(now_epoch()))
    } else {
        env["timestamp"].clone()
    };
    e["message_type"] = env
        .get("message_type")
        .cloned()
        .unwrap_or_else(|| json!("text"));
    let records = list(env, "media")?;
    e["media_urls"] = Value::Array(vec![json!(""); records.len()]);
    super::session_moa_turn::restore_moa_turn(env, &mut e)?;
    let b = validate(host, &e, &env["provenance"], true)?;
    if let Some(preset) = e["_moa_preset"].as_str() {
        if !host.allow_moa_preset(&e, preset) {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
    }
    if env["route"].as_str() != Some(b.route.as_str())
        || host.route(available_source)? != b.route
        || session_id.is_empty()
        || b.session_id.as_deref() != Some(session_id)
    {
        return Err(AuthorityRefusal::new("admission_conflict"));
    }
    if b.adapter != adapter {
        return Err(AuthorityRefusal::new("not_found"));
    }
    if (!env["private_reply"].is_null() && !env["private_reply"].is_boolean())
        || env["private_reply"].as_bool() != b.private_reply
    {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    if !records.is_empty() {
        let urls = host.restore_media(records)?;
        if urls.len() != records.len()
            || urls
                .iter()
                .any(|v| v.as_str().is_none_or(|s| !Path::new(s).is_absolute()))
        {
            return Err(bad("media"));
        }
        e["media_urls"] = Value::Array(urls);
    }
    e["_restored_native_input"] = json!(e["inherit_channel_pin"] != true);
    Ok(e)
}
pub fn check_native_route(
    host: &impl NativeHost,
    payload: &Value,
    session_id: &str,
    available_source: &Value,
    adapter: &str,
) -> SessionResult<(Value, String)> {
    let e = restore_native(host, payload, session_id, available_source, adapter)?;
    Ok((e["source"].clone(), host.route(&e["source"])?))
}

crate::native::inputs::fields! {
    Metadata {
        whatsapp_from_owner,
        whatsapp_native,
        whatsapp_native_type,
    }
}

pub const WHATSAPP_NATIVE_MAX_BYTES: usize = 16 * 1024;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        media => [],
        message_type => "text",
    }
}

crate::native::inputs::required! {
    Envelope {
        automation,
        event,
        provenance,
        route,
        source,
        timestamp,
    }
    Legacy {
        native_text_v1,
    }
    Payload {
        native_text_v1,
        text,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Envelope {
        automation ["automation"],
        provenance ["provenance"],
        webhook_delivery ["webhook_delivery"],
    }
    Provenance {
        relay ["relay"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Envelope {
        webhook_route,
    }
    Provenance {
        transport_home,
    }
}

crate::native::inputs::assign! {
    EncodedSource {
        set_is_bot ["is_bot"],
    }
    Envelope {
        set_media ["media"],
        set_message_type ["message_type"],
        set_provenance ["provenance"],
        set_webhook_delivery ["webhook_delivery"],
        set_webhook_identity ["webhook_identity"] => 1,
        set_webhook_route ["webhook_route"],
    }
    Projected {
        set_whatsapp_native ["whatsapp_native"],
    }
}
