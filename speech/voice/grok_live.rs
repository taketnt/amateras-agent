use super::live_policy::{openai_function_tools, realtime_instructions};
use serde_json::{json, Value};
pub const DEFAULT_GROK_LIVE_MODEL: &str = "grok-voice-latest";
pub const DEFAULT_GROK_LIVE_VOICE: &str = "ara";
pub const INPUT_SAMPLE_RATE: usize = 16000;
pub const OUTPUT_SAMPLE_RATE: usize = 24000;
pub fn build_session_update(section: &Value, history: &Value) -> Value {
    let voice = section["voice"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_GROK_LIVE_VOICE);
    json!({"type":"session.update","session":{"voice":voice,"instructions":realtime_instructions(section,history),
        "turn_detection":{"type":"server_vad","silence_duration_ms":700},
        "audio":{"input":{"format":{"type":"audio/pcm","rate":INPUT_SAMPLE_RATE},"transcription":{"model":"grok-transcribe"}},
        "output":{"format":{"type":"audio/pcm","rate":OUTPUT_SAMPLE_RATE}}},"tools":openai_function_tools()}})
}
