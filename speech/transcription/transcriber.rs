use super::{
    audio::validate_audio_file,
    local::{normalize_local_model, normalize_local_stt_language},
    settings::{error_result, ok_result, DEFAULT_LOCAL_STT_LANGUAGE},
};
use crate::utils::booleans::parse_bool;
use serde_json::Value;
use std::path::Path;

pub fn is_stt_enabled(cfg: &Value) -> bool {
    parse_bool(&cfg["enabled"], true)
}
pub fn resolve_stt_language(
    provider: &str,
    cfg: &Value,
    extra_keys: &[&str],
    host_language: Option<&str>,
) -> Option<String> {
    let section = &cfg[provider];
    std::iter::once(section["language"].as_str())
        .chain(extra_keys.iter().map(|k| section[*k].as_str()))
        .chain([cfg["language"].as_str(), host_language])
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_owned)
}
/// A single explicitly approved, installed local route. No fallback or retry.
pub fn transcribe_audio(
    path: &Path,
    cfg: &Value,
    approved_provider: Option<&str>,
    run: impl FnOnce(&Path, &str, &str, &str) -> Result<String, String>,
) -> Value {
    let Some(provider) = cfg["provider"].as_str() else {
        return error_result("Explicit transcription provider required");
    };
    if !is_stt_enabled(cfg)
        || !matches!(provider, "local" | "local_command")
        || Some(provider) != approved_provider
    {
        return error_result("Transcription route not authorized");
    }
    if let Err(err) = validate_audio_file(path, false) {
        return error_result(&err);
    }
    let model = normalize_local_model(cfg["local"]["model"].as_str().unwrap_or_default());
    let lang = resolve_stt_language("local", cfg, &[], None)
        .and_then(|s| normalize_local_stt_language(&s, None));
    match run(
        path,
        provider,
        model,
        lang.as_deref().unwrap_or(DEFAULT_LOCAL_STT_LANGUAGE),
    ) {
        Ok(text) => ok_result(text.trim(), provider),
        Err(err) => error_result(&err),
    }
}
