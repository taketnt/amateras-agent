use super::live_policy::greeting_text;
use serde_json::{json, Value};
pub const AUTO_ORDER: [&str; 3] = ["gpt-live", "grok-live", "gemini-live"];
pub fn normalize_voice_chat_mode(raw: &str) -> Option<&'static str> {
    Some(
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "auto" => "auto",
            "chained" => "chained",
            "gpt-live" | "gptlive" | "live" | "openai" => "gpt-live",
            "grok-live" | "grok" | "groklive" | "grok-voice" | "xai" => "grok-live",
            "gemini-live" | "geminilive" | "gemini" => "gemini-live",
            "elevenlabs-live" | "elevenlabs" | "elevenlabslive" | "eleven-live" | "11labs" => {
                "elevenlabs-live"
            }
            _ => return None,
        },
    )
}
pub fn voice_chat_mode(voice: &Value) -> &'static str {
    match &voice["voice_chat_mode"] {
        Value::Null => "auto",
        Value::String(s) if s.trim().is_empty() => "auto",
        Value::String(s) => normalize_voice_chat_mode(s).unwrap_or("chained"),
        _ => "chained",
    }
}
pub fn resolve_voice_live_status(voice: &Value, available: impl Fn(&str) -> bool) -> Value {
    let selected = voice_chat_mode(voice);
    let mut engines = json!({});
    for (name, key, model, default_voice) in [
        (
            "gpt-live",
            "gpt_live",
            super::live::DEFAULT_LIVE_MODEL,
            super::live::DEFAULT_LIVE_VOICE,
        ),
        (
            "gemini-live",
            "gemini_live",
            super::gemini_live::DEFAULT_GEMINI_LIVE_MODEL,
            super::gemini_live::DEFAULT_GEMINI_LIVE_VOICE,
        ),
        (
            "grok-live",
            "grok_live",
            super::grok_live::DEFAULT_GROK_LIVE_MODEL,
            super::grok_live::DEFAULT_GROK_LIVE_VOICE,
        ),
        (
            "elevenlabs-live",
            "elevenlabs_live",
            super::elevenlabs_live::DEFAULT_ELEVENLABS_LIVE_MODEL,
            super::elevenlabs_live::DEFAULT_ELEVENLABS_LIVE_VOICE,
        ),
    ] {
        let active = available(name);
        engines[name] = json!({"available":active,"model":voice[key]["model"].as_str().unwrap_or(model),
            "voice":voice[key]["voice"].as_str().unwrap_or(default_voice),"reason":(!active).then_some("Unavailable")});
    }
    let candidates: Vec<_> = AUTO_ORDER
        .into_iter()
        .filter(|s| engines[*s]["available"] == true)
        .collect();
    let mode = if selected == "auto" {
        candidates.first().copied().unwrap_or("chained")
    } else {
        selected
    };
    let mut result = engines.get(mode).cloned().unwrap_or_else(|| {
        json!({"available":false,"model":"","voice":"",
        "reason":(selected!="chained").then_some("No authorized realtime voice engine")})
    });
    result["mode"] = json!(mode);
    result["selected"] = json!(selected);
    result["engines"] = engines;
    result["auto_candidates"] = json!(candidates);
    result["greeting"] = json!(!greeting_text(voice).is_empty());
    result
}
