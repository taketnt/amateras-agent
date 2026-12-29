//! Expose local capabilities only. No keys, login state, URLs or raw config.
use serde_json::{json, Value};
pub fn stt_hallucination_filter() -> Value {
    let mut phrases = super::super::voice_mode_transcript::WHISPER_HALLUCINATIONS.to_vec();
    phrases.sort_unstable();
    json!({"phrases":phrases,"repeat_regex":r"^(?:thank you|thanks|bye|you|ok|okay|the end|[.,!\s])+$"})
}
#[derive(Default)]
pub struct Capabilities {
    pub tts: bool,
    pub streaming: bool,
    pub streaming_conversation: bool,
    pub preview: bool,
    pub preview_conversation: bool,
}
pub fn resolve_client_voice_config(c: &Capabilities) -> Value {
    json!({"tts":{"mode":"local","available":c.tts},
        "stt":{"mode":"local","streaming":c.streaming,"streaming_conversation":c.streaming_conversation,
            "preview":c.preview,"preview_conversation":c.preview_conversation,"hallucination_filter":stt_hallucination_filter()}})
}
