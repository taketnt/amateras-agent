//! Speech request data only. The host chooses the destination and authorizes each operation.
use serde_json::{json, Value};
pub const TTS_RESPONSE_BODY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
pub const TTS_RESPONSE_BODY_CHUNK_BYTES: usize = 64 * 1024;
pub fn config_bool(value: &Value, default: bool) -> bool {
    if let Some(b) = value.as_bool() {
        return b;
    }
    if let Some(n) = value.as_f64() {
        return n != 0.0;
    }
    match value
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "1" | "true" | "yes" | "on" | "enabled" => true,
        "0" | "false" | "no" | "off" | "disabled" => false,
        _ => default,
    }
}
pub fn tts_response_format_from_path(path: &str) -> &'static str {
    if path.ends_with(".ogg") {
        "opus"
    } else if path.ends_with(".wav") {
        "wav"
    } else if path.ends_with(".flac") {
        "flac"
    } else {
        "mp3"
    }
}
pub fn read_tts_response_bytes(
    reader: impl std::io::Read,
    limit: Option<usize>,
) -> Result<Vec<u8>, &'static str> {
    use std::io::Read;
    let limit = limit
        .unwrap_or(TTS_RESPONSE_BODY_LIMIT_BYTES)
        .min(TTS_RESPONSE_BODY_LIMIT_BYTES);
    let mut data = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "speech response read failed")?;
    if data.len() > limit {
        return Err("oversized speech response");
    }
    Ok(data)
}
pub fn read_tts_response_json(
    reader: impl std::io::Read,
    limit: Option<usize>,
) -> Result<Value, &'static str> {
    serde_json::from_slice::<Value>(&read_tts_response_bytes(reader, limit)?)
        .ok()
        .filter(Value::is_object)
        .ok_or("invalid speech response")
}
pub const DEFAULT_ELEVENLABS_VOICE_ID: &str = "pNInz6obpgDQGcFmaJgB";
pub const DEFAULT_ELEVENLABS_MODEL_ID: &str = "eleven_multilingual_v2";
pub const DEFAULT_ELEVENLABS_STREAMING_MODEL_ID: &str = "eleven_flash_v2_5";
pub fn elevenlabs_payload(text: &str, path: &str, cfg: &Value, streaming: bool) -> Value {
    let c = &cfg["elevenlabs"];
    let model = if streaming {
        c["streaming_model_id"]
            .as_str()
            .unwrap_or(DEFAULT_ELEVENLABS_STREAMING_MODEL_ID)
    } else {
        c["model_id"]
            .as_str()
            .unwrap_or(DEFAULT_ELEVENLABS_MODEL_ID)
    };
    let format = if streaming {
        "pcm_24000"
    } else if path.ends_with(".ogg") {
        "opus_48000_64"
    } else {
        "mp3_44100_128"
    };
    json!({"text":text,"voice_id":c["voice_id"].as_str().unwrap_or(DEFAULT_ELEVENLABS_VOICE_ID),"model_id":model,"output_format":format})
}
