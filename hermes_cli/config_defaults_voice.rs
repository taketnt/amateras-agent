//! Caller-controlled local recording defaults. No live service or login is selected.
use crate::speech::voice::mode::{SILENCE_DURATION_SECONDS, SILENCE_RMS_THRESHOLD};
use serde_json::{json, Value};

pub fn voice_defaults() -> Value {
    json!({
        "voice_chat_mode":"chained",
        "greeting":false,
        "record_key":"ctrl+b",
        "submit_mode":"draft",
        "max_recording_seconds":120,
        "input_device":null,
        "output_device":null,
        "auto_tts":false,
        "auto_tts_mode":"all",
        "client_direct":false,
        "concise_responses":true,
        "instructions":"",
        "beep_enabled":true,
        "beep_volume":0.3,
        "thinking_sound":true,
        "silence_threshold":SILENCE_RMS_THRESHOLD as u64,
        "silence_duration":SILENCE_DURATION_SECONDS,
        "barge_in":true,
        "barge_in_grace_seconds":0.5,
        "barge_in_threshold_multiplier":3.0,
        "streaming_stt":"off",
        "endpoint_ms":600,
        "endpoint_max_ms":1400,
        "stop_phrases":["stop"]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_before_submission() {
        let voice = voice_defaults();
        assert_eq!(voice["submit_mode"], "draft");
        assert_eq!(voice["auto_tts"], false);
        assert!(voice["input_device"].is_null());
        assert_eq!(crate::speech::voice::mode::beep_volume(&voice), 0.3);
    }
}
