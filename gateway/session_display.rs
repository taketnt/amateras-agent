//! Presentation fields are scoped to one admitted turn.
use crate::agent::reply_quote::normalize_reply_to;
use serde_json::{json, Value};
pub fn submit_display_fields(params: &Value) -> Value {
    let mut out = json!({});
    for k in ["display_kind", "title_preview", "reply_to"] {
        if let Some(v) = params.get(k) {
            out[k] = v.clone()
        }
    }
    out
}
pub fn admit_display(params: &Value) -> Result<Value, &'static str> {
    let mut out = json!({});
    if !params["display_kind"].is_null() {
        if params["display_kind"] != "hidden" {
            return Err("invalid_params");
        }
        out["kind"] = json!("hidden")
    }
    if !params["title_preview"].is_null() {
        let preview = params["title_preview"].as_str().ok_or("invalid_params")?;
        if !preview.trim().is_empty() {
            out["title_preview"] = json!(preview.chars().take(1000).collect::<String>())
        }
    }
    if !params["reply_to"].is_null() {
        out["reply_to"] = normalize_reply_to(&params["reply_to"]).ok_or("invalid_params")?
    }
    Ok(if out == json!({}) {
        out
    } else {
        json!({"display_v1":out})
    })
}
pub fn restore_display(committed: &Value) -> Result<Value, &'static str> {
    if !committed.is_object() {
        return Err("invalid_params");
    }
    let wire = json!({"display_kind":committed["kind"],"title_preview":committed["title_preview"],"reply_to":committed["reply_to"]});
    if &admit_display(&wire)?["display_v1"] != committed {
        return Err("invalid_params");
    }
    Ok(committed.clone())
}
pub struct TurnDisplay {
    admission: String,
    display: Value,
    submission: Value,
}
impl TurnDisplay {
    pub fn new(
        admission: &str,
        committed: Option<&Value>,
        id: &str,
        ids: &[String],
    ) -> Result<Self, &'static str> {
        if admission.is_empty() {
            return Err("invalid_params");
        }
        let display = committed
            .map(restore_display)
            .transpose()?
            .unwrap_or_else(|| json!({}));
        let submission = if id.is_empty() {
            json!({})
        } else if let Some(first) = ids.first() {
            json!({"submission_id":first,"submission_ids":ids})
        } else {
            json!({"submission_id":id})
        };
        Ok(Self {
            admission: admission.into(),
            display,
            submission,
        })
    }
    fn matches(&self, event: &Value) -> bool {
        event["_admission_id"] == self.admission || event["message_id"] == self.admission
    }
    pub fn admission_display(&self, event: &Value) -> Value {
        if event["message_id"] == self.admission {
            self.display.clone()
        } else {
            json!({})
        }
    }
    pub fn admission_submission(&self, event: &Value) -> Value {
        if self.matches(event) {
            self.submission.clone()
        } else {
            json!({})
        }
    }
}
impl TurnDisplay {
    pub fn worker_display_kwargs(&self) -> Value {
        let mut out = json!({});
        if self.display["kind"] == "hidden" {
            out["persist_user_display_kind"] = json!("hidden")
        }
        for k in ["title_preview", "reply_to"] {
            if let Some(v) = self.display.get(k) {
                out["persist_user_display_metadata"][k] = v.clone()
            }
        }
        out
    }
}
fn needs_enrichment(native: &Value) -> bool {
    let e = &native["event"];
    let src = native
        .get("source")
        .filter(|v| v.is_object())
        .unwrap_or(&e["source"]);
    let chat = src["chat_type"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let present = |k: &str| e[k].as_str().is_some_and(|s| !s.is_empty());
    !matches!(chat.as_str(), "" | "dm" | "direct" | "private")
        || (present("reply_to_text") && present("reply_to_message_id"))
        || present("channel_context")
        || matches!(
            native["message_type"]
                .as_str()
                .or_else(|| e["message_type"].as_str()),
            Some("voice" | "audio" | "video")
        )
        || e["media_types"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|m| m.starts_with("audio/") || m.starts_with("video/"))
}
pub fn start_user_prompt_payload(row: &Value) -> Value {
    let p = &row["payload"];
    let native = &p["native_text_v1"];
    if !p.is_object()
        || p["local_automation_v1"].is_object()
        || native["automation"].is_object()
        || p["display_v1"]["kind"] == "hidden"
    {
        return json!({});
    }
    let mut out = json!({});
    if let Some(id) = row["submission_ids"][0]
        .as_str()
        .or_else(|| row["request_id"].as_str())
        .filter(|s| !s.is_empty())
    {
        out["user_submission_id"] = json!(id)
    }
    let batch = row["batch_ids"].as_array().is_some_and(|v| !v.is_empty());
    if batch {
        out["user_prompt_batch"] = json!(true)
    }
    if batch || p["display_v1"]["reply_to"].is_object() {
        out["user_prompt_deferred"] = json!(true)
    }
    if needs_enrichment(native) {
        out["user_prompt_deferred"] = json!(true);
        return out;
    }
    let text = if batch {
        row["goal_reply"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r[1].as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        p["text"]
            .as_str()
            .or_else(|| native["event"]["text"].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let mut refs = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let event = &native["event"];
    let list = native
        .get("media")
        .filter(|v| v.as_array().is_some_and(|l| !l.is_empty()))
        .unwrap_or(&event["media_urls"]);
    let att = &p["attachments_v1"];
    for (media, types) in [
        (&att["media"], &att["media_types"]),
        (list, &event["media_types"]),
    ] {
        for (i, item) in media.as_array().into_iter().flatten().enumerate() {
            let Some(path) = item
                .get("path")
                .unwrap_or(item)
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && seen.insert(*s))
            else {
                continue;
            };
            let suffix = path
                .rsplit_once('.')
                .map(|(_, s)| s.to_ascii_lowercase())
                .unwrap_or_default();
            let image = types[i].as_str().filter(|s| !s.is_empty()).map_or_else(
                || {
                    matches!(
                        suffix.as_str(),
                        "avif" | "bmp" | "gif" | "heic" | "heif" | "jpeg" | "jpg" | "png" | "webp"
                    )
                },
                |mime| mime.to_ascii_lowercase().starts_with("image/"),
            );
            let prefix = if image { "@image:" } else { "@file:" };
            refs.push(format!(
                "{prefix}{}",
                crate::agent::context_references::format_reference_value(path)
            ));
        }
    }
    if text.chars().count() <= 65536 && !refs.is_empty() {
        out["user_attachment_refs"] = json!(refs)
    }
    if text.chars().count() > 65536 || p["images"].is_array() {
        out["user_prompt_deferred"] = json!(true)
    }
    if !text.trim().is_empty() && text.chars().count() <= 65536 {
        out["user_text"] = json!(text)
    }
    if refs.is_empty()
        && out.get("user_text").is_none()
        && out.get("user_prompt_deferred").is_none()
    {
        return json!({});
    }
    out
}
pub fn claim_start_fields(row: &Value) -> Value {
    let card = super::session_automation::admission_display(&row["payload"]);
    if card.get("display_kind").is_some() {
        card
    } else {
        start_user_prompt_payload(row)
    }
}

pub fn matches_image_suffixes(value: &str) -> bool {
    matches!(
        value,
        ".avif" | ".bmp" | ".gif" | ".heic" | ".heif" | ".jpeg" | ".jpg" | ".png" | ".webp"
    )
}

crate::native::inputs::fields! {
    Event {
        channel_context,
        media_types,
        media_urls,
        message_type,
        reply_to_message_id,
        reply_to_text,
        source,
    }
    Params {
        display_kind,
        reply_to,
        title_preview,
    }
    Payload {
        attachments_v1,
        local_automation_v1,
        text,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        path,
    }
    Row {
        batch_ids,
        goal_reply,
        request_id,
        submission_ids,
    }
}

pub const TITLE_PREVIEW_LIMIT: usize = 1000;
pub const START_USER_TEXT_LIMIT: usize = 65_536;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        reply_to,
    }
    NativeEvent {
        text => "",
    }
    Source {
        chat_type || "",
    }
}

crate::native::inputs::required! {
    Committed {
        reply_to,
        title_preview,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Committed {
        title_preview_or_reply_to ["title_preview", "reply_to"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Att {
        media,
        media_types,
    }
    Committed {
        kind,
        reply_to,
        title_preview,
    }
    Native {
        event,
        media,
        message_type,
        source,
    }
    Out {
        user_prompt_deferred,
    }
}

crate::native::inputs::assign! {
    Committed {
        set_kind ["kind"],
        set_reply_to ["reply_to"],
        set_title_preview ["title_preview"],
    }
    Out {
        set_user_attachment_refs ["user_attachment_refs"],
        set_user_prompt_batch ["user_prompt_batch"] => true,
        set_user_prompt_deferred ["user_prompt_deferred"] => true,
        set_user_submission_id ["user_submission_id"],
        set_user_text ["user_text"],
    }
}

crate::native::inputs::checks! {
    Event {
        has_channel_context ["channel_context"] truthy,
        has_reply_to_message_id ["reply_to_message_id"] truthy,
        has_reply_to_text ["reply_to_text"] truthy,
    }
    Params {
        reply_to_is_not_null ["reply_to"] ne => null,
    }
    Payload {
        has_local_automation_v1 ["local_automation_v1"] truthy,
    }
    Row {
        has_batch_ids ["batch_ids"] truthy,
    }
}

crate::native::inputs::normalized! {
    Source {
        chat_type_strip_lower ["chat_type"] trim_lower true true => "",
    }
}
