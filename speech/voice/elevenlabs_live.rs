use super::live_policy::{openai_function_tools, realtime_instructions};
use serde_json::{json, Value};
pub const DEFAULT_ELEVENLABS_LIVE_MODEL: &str = "eleven_realtime_v1_mini";
pub const DEFAULT_ELEVENLABS_LIVE_VOICE: &str = "brian";
pub fn build_session(section: &Value, history: &Value) -> Value {
    let voice = section["voice"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_ELEVENLABS_LIVE_VOICE);
    let model = section["model"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_ELEVENLABS_LIVE_MODEL);
    json!({"type":"realtime","model":model,"instructions":realtime_instructions(section,history),
        "output_modalities":["audio"],"audio":{"input":{"format":{"type":"audio/pcm","rate":24000},
        "turn_detection":{"type":"semantic_vad","eagerness":"medium"}},
        "output":{"format":{"type":"audio/pcm"},"voice":voice}},
        "tools":openai_function_tools(),"max_duration_seconds":600})
}
