//! Provider-neutral transcription settings. No environment lookups or installation.
use serde_json::{json, Value};
pub const DEFAULT_PROVIDER: &str = "local";
pub const DEFAULT_LOCAL_MODEL: &str = "base";
pub const DEFAULT_LOCAL_STT_LANGUAGE: &str = "en";
pub const DEFAULT_STT_TIMEOUT: f64 = 60.;
pub const LOCAL_STT_COMMAND_ENV: &str = "AMATERAS_LOCAL_STT_COMMAND";
pub const LOCAL_STT_LANGUAGE_ENV: &str = "AMATERAS_LOCAL_STT_LANGUAGE";
pub const MAX_FILE_SIZE: u64 = 25 * 1024 * 1024;
pub const SUPPORTED_FORMATS: [&str; 13] = [
    ".mp3", ".mp4", ".mpeg", ".mpga", ".m4a", ".wav", ".webm", ".ogg", ".oga", ".opus", ".aac",
    ".flac", ".caf",
];
pub const LOCAL_NATIVE_AUDIO_FORMATS: [&str; 3] = [".wav", ".aiff", ".aif"];
pub const LOCAL_MODELS: [&str; 6] = ["base", "tiny", "small", "medium", "large-v3", "turbo"];
pub fn error_result(error: &str) -> Value {
    json!({"success":false,"transcript":"","error":error})
}
pub fn ok_result(transcript: &str, provider: &str) -> Value {
    json!({"success":true,"transcript":transcript,"provider":provider})
}
pub fn config_number(cfg: &Value, key: &str, default: f64) -> f64 {
    cfg[key]
        .as_f64()
        .or_else(|| cfg[key].as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}
pub fn process_error_detail<'a>(stderr: &'a str, stdout: &'a str, default: &'a str) -> &'a str {
    [stderr.trim(), stdout.trim()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or(default)
}
