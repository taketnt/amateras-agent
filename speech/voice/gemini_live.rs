use super::live_policy::{gemini_function_declarations, realtime_instructions};
use serde_json::{json, Value};
pub const DEFAULT_GEMINI_LIVE_MODEL: &str = "gemini-3.8-live";
pub const DEFAULT_GEMINI_LIVE_VOICE: &str = "Kore";
pub fn valid_model_id(model: &str) -> bool {
    (2..=81).contains(&model.len())
        && model.as_bytes()[0].is_ascii_alphanumeric()
        && model
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'.')
}
pub fn activity_detection(mode: &str) -> Value {
    let (sensitivity, ms) = match mode.trim().to_ascii_lowercase().as_str() {
        "patient" => ("END_SENSITIVITY_LOW", 900),
        "snappy" => ("END_SENSITIVITY_HIGH", 350),
        _ => return json!({}),
    };
    json!({"automaticActivityDetection":{"endOfSpeechSensitivity":sensitivity,"silenceDurationMs":ms}})
}
pub fn build_gemini_setup(section: &Value, history: &Value) -> Result<Value, &'static str> {
    let model = section["model"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_GEMINI_LIVE_MODEL)
        .trim();
    let model = model.strip_prefix("models/").unwrap_or(model);
    if !valid_model_id(model) {
        return Err("invalid Gemini Live model id");
    }
    let voice = section["voice"]
        .as_str()
        .map(str::trim)
        .filter(|s| {
            (2..=41).contains(&s.len())
                && s.as_bytes()[0].is_ascii_alphabetic()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
        .unwrap_or(DEFAULT_GEMINI_LIVE_VOICE);
    let mut setup = json!({"model":format!("models/{model}"),"generationConfig":{"responseModalities":["AUDIO"],
        "speechConfig":{"voiceConfig":{"prebuiltVoiceConfig":{"voiceName":voice}}}},
        "systemInstruction":{"parts":[{"text":realtime_instructions(section,history)}]},
        "tools":[{"functionDeclarations":gemini_function_declarations()}],
        "inputAudioTranscription":{},"outputAudioTranscription":{},
        "contextWindowCompression":{"slidingWindow":{}},"sessionResumption":{}});
    let activity = activity_detection(section["turn_detection"].as_str().unwrap_or_default());
    if activity != json!({}) {
        setup["realtimeInputConfig"] = activity;
    }
    Ok(setup)
}
