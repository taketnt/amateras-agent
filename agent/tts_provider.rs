use super::provider_base::{CatalogProviderBase, ProviderBase};
use serde_json::Value;
use std::path::Path;
pub const DEFAULT_OUTPUT_FORMAT: &str = "mp3";
pub const VALID_OUTPUT_FORMATS: [&str; 5] = ["mp3", "wav", "ogg", "opus", "flac"];
pub fn resolve_output_format(value: Option<&str>) -> &'static str {
    let key = value.unwrap_or_default().trim();
    VALID_OUTPUT_FORMATS
        .into_iter()
        .find(|s| s.eq_ignore_ascii_case(key))
        .unwrap_or(DEFAULT_OUTPUT_FORMAT)
}
#[derive(Default)]
pub struct Options<'a> {
    pub voice: Option<&'a str>,
    pub model: Option<&'a str>,
    pub speed: Option<f64>,
    pub format: Option<&'a str>,
    pub extra: Value,
}
impl Options<'_> {
    pub fn output_format(&self, streaming: bool) -> &'static str {
        resolve_output_format(self.format.or(streaming.then_some("opus")))
    }
}
pub type AudioStream<'a> = Box<dyn Iterator<Item = Result<Vec<u8>, String>> + Send + 'a>;
pub trait TtsProvider: CatalogProviderBase {
    fn streams_pcm(&self) -> bool {
        false
    }
    fn stream_sample_rate(&self) -> Option<u32> {
        None
    }
    fn list_voices(&self) -> Vec<Value> {
        Vec::new()
    }
    fn default_voice(&self) -> Option<String> {
        self.list_voices().first()?["id"]
            .as_str()
            .map(str::to_owned)
    }
    fn synthesize(
        &self,
        text: &str,
        output: &Path,
        options: &Options<'_>,
    ) -> Result<String, String>;
    fn stream<'a>(
        &'a self,
        _text: &'a str,
        _options: &'a Options<'a>,
    ) -> Result<AudioStream<'a>, String> {
        Err(format!(
            "TTS provider {} does not support streaming",
            self.name()
        ))
    }
    fn warm(&self) {}
    fn release(&self) {}
    fn voice_compatible(&self) -> bool {
        false
    }
}
