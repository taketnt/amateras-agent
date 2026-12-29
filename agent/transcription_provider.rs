//! Single-utterance, profile-local speech-to-text contracts.
use super::provider_base::{CatalogProviderBase, ProviderBase};
use crate::speech::transcription::settings::{error_result, ok_result};
use serde_json::Value;
use std::path::Path;

pub fn transcription_result(provider: &str, result: Result<String, String>) -> Value {
    match result {
        Ok(text) => ok_result(&text, provider),
        Err(message) => {
            let mut value = error_result(&message);
            value["provider"] = Value::String(provider.to_owned());
            value
        }
    }
}

pub trait TranscriptionProvider: CatalogProviderBase {
    /// The caller has already validated the audio file and selected this backend.
    fn transcribe(
        &self,
        file_path: &Path,
        model: Option<&str>,
        language: Option<&str>,
        extra: &Value,
    ) -> Value;
    fn streaming_capable(&self) -> bool {
        false
    }
    fn open_stream_session(
        &self,
        _language: Option<&str>,
        _prompt: Option<&str>,
    ) -> Result<Box<dyn TranscriptionStreamSession>, String> {
        Err(format!(
            "{} does not support live streaming transcription",
            self.name()
        ))
    }
}

pub trait TranscriptionStreamSession: Send {
    /// One feeder, 16 kHz mono little-endian signed 16-bit PCM.
    fn push_audio(&mut self, chunk: &[u8]);
    fn finalize(self: Box<Self>) -> Value;
    fn partial_transcript(&self) -> &str {
        ""
    }
}
