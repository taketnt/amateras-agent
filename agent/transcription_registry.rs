use super::{
    provider_registry::{lower_key, ProviderRegistry},
    transcription_provider::TranscriptionProvider,
};
use crate::speech::transcription::{
    audio::validate_audio_file,
    settings::error_result,
    transcriber::{is_stt_enabled, resolve_stt_language},
};
use serde_json::Value;
use std::path::Path;

pub const BUILTIN_STT_PROVIDERS: &[&str] = &[
    "local",
    "local_command",
    "groq",
    "openai",
    "mistral",
    "xai",
    "elevenlabs",
    "deepinfra",
    "gemini",
];
pub type TranscriptionRegistry = ProviderRegistry<dyn TranscriptionProvider>;
pub fn new_registry() -> TranscriptionRegistry {
    ProviderRegistry::new(lower_key, BUILTIN_STT_PROVIDERS)
}

/// Only the explicitly approved local plugin receives the validated path.
pub fn transcribe_plugin(
    registry: &TranscriptionRegistry,
    home: &Path,
    path: &Path,
    cfg: &Value,
    approved: &std::sync::Arc<dyn TranscriptionProvider>,
    extra: &Value,
) -> Value {
    let key = lower_key(cfg["provider"].as_str().unwrap_or_default());
    if !is_stt_enabled(cfg) || key.is_empty() || BUILTIN_STT_PROVIDERS.contains(&key.as_str()) {
        return error_result("Transcription plugin not selected");
    }
    let Some(provider) = registry.get_provider(&key, home) else {
        return error_result("Unknown transcription plugin");
    };
    if !std::sync::Arc::ptr_eq(&provider, approved) || !provider.is_available() {
        return error_result("Transcription plugin unavailable or unauthorized");
    }
    if let Err(e) = validate_audio_file(path, false) {
        return error_result(&e);
    }
    let model = cfg[key.as_str()]["model"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| provider.default_model());
    let language = resolve_stt_language(&key, cfg, &[], None);
    provider.transcribe(path, model.as_deref(), language.as_deref(), extra)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{
        provider_base::CatalogProviderBase, transcription_provider::transcription_result,
    };
    use std::sync::Arc;
    struct Stub(&'static str);
    impl CatalogProviderBase for Stub {
        fn catalog_name(&self) -> &str {
            self.0
        }
    }
    impl TranscriptionProvider for Stub {
        fn transcribe(&self, _: &Path, _: Option<&str>, _: Option<&str>, _: &Value) -> Value {
            transcription_result(self.0, Err("unavailable".into()))
        }
    }
    #[test]
    fn builtin_and_profile_boundaries() {
        let mut registry = new_registry();
        assert_eq!(
            registry.register(Arc::new(Stub(" Local_Command ")), None),
            Ok(false)
        );
        let a = Path::new("a");
        registry
            .register(Arc::new(Stub("Example")), Some(a))
            .unwrap();
        assert!(registry.get_provider("example", Path::new("b")).is_none());
        let p = registry.get_provider(" EXAMPLE ", a).unwrap();
        assert!(!p.streaming_capable());
        assert!(p.open_stream_session(None, None).is_err());
        let e = p.transcribe(a, None, None, &Value::Null);
        assert_eq!(e["provider"], "Example");
        assert_eq!(e["transcript"], "");
    }
}
