use super::providers::tts_response_format_from_path;
use serde_json::{json, Value};
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-4o-mini-tts";
pub const DEFAULT_OPENAI_VOICE: &str = "marin";
pub const PORTABLE_OPENAI_VOICE: &str = "alloy";
fn instructed(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    model.starts_with("gpt-") && model.contains("tts")
}
pub fn default_openai_voice(model: &str, official: bool) -> &'static str {
    if official && (instructed(model) || model.starts_with("gpt-realtime")) {
        DEFAULT_OPENAI_VOICE
    } else {
        PORTABLE_OPENAI_VOICE
    }
}
pub fn openai_tts_instructions<'a>(section: &'a Value, model: &str) -> &'a str {
    if instructed(model) {
        section["instructions"].as_str().unwrap_or("").trim()
    } else {
        ""
    }
}
pub fn openai_extra_body(section: &Value) -> Value {
    let mut body = json!({});
    if let Some(lang) = section["language"].as_str().filter(|s| !s.is_empty()) {
        body["lang_code"] = json!(lang);
    }
    if section["consent_attestation"] == true {
        body["consent_attestation"] = json!(true);
    }
    body
}
pub fn speech_payload(
    text: &str,
    path: &str,
    cfg: &Value,
    official: bool,
    idempotency_key: &str,
) -> Result<Value, &'static str> {
    if idempotency_key.is_empty()
        || !idempotency_key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err("invalid idempotency key");
    }
    let c = &cfg["openai"];
    let model = c["model"].as_str().unwrap_or(DEFAULT_OPENAI_MODEL);
    if model.starts_with("gpt-realtime") {
        return Err("explicit realtime session required");
    }
    let voice = c["voice"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default_openai_voice(model, official));
    let speed = c["speed"]
        .as_f64()
        .or_else(|| cfg["speed"].as_f64())
        .unwrap_or(1.0);
    let mut body = json!({"model":model,"voice":voice,"input":text,"response_format":tts_response_format_from_path(path),"extra_headers":{"x-idempotency-key":idempotency_key}});
    if speed != 1.0 {
        body["speed"] = json!(speed.clamp(0.25, 4.0));
    }
    let instructions = openai_tts_instructions(c, model);
    if !instructions.is_empty() {
        body["instructions"] = json!(instructions);
    }
    let extra = openai_extra_body(c);
    if extra.as_object().is_some_and(|x| !x.is_empty()) {
        body["extra_body"] = extra;
    }
    Ok(body)
}
pub fn format_fallback(
    request: &Value,
    status: u16,
    detail: &str,
    fresh_id: &str,
) -> Option<Value> {
    if !matches!(status, 400 | 422)
        || !detail.contains("response_format")
        || request["response_format"] != "opus"
        || fresh_id.is_empty()
        || request["extra_headers"]["x-idempotency-key"] == fresh_id
        || !fresh_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return None;
    }
    let mut retry = request.clone();
    retry["response_format"] = json!("mp3");
    retry["extra_headers"] = json!({"x-idempotency-key":fresh_id});
    Some(retry)
}
