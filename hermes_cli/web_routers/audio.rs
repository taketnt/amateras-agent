use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("POST", "/api/audio/transcribe", "transcribe_audio_upload")
        .router("audio")
        .body("AudioTranscriptionRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/audio/voice-config", "get_client_voice_config")
        .router("audio")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/audio/voice-live/status",
        "get_voice_live_status",
    )
    .router("audio")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/audio/voice-live/session",
        "create_voice_live_session",
    )
    .router("audio")
    .body("VoiceLiveSessionRequest", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/audio/voice-live/release",
        "release_voice_live_session",
    )
    .router("audio")
    .body("VoiceLiveReleaseRequest", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/audio/voice-live/gemini/models",
        "get_gemini_live_models",
    )
    .router("audio")
    .params(&[
        Param::new("include_all", Kind::Bool, false).fallback("false"),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/audio/elevenlabs/voices",
        "get_elevenlabs_voices",
    )
    .router("audio")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/audio/speak", "speak_text")
        .router("audio")
        .body("TTSSpeakRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/audio/tts-lease", "tts_lease")
        .router("audio")
        .body("TTSLeaseRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/audio/stt-lease", "stt_lease")
        .router("audio")
        .body("STTLeaseRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "WEBSOCKET",
        "/api/audio/transcribe-stream",
        "transcribe_stream_ws",
    )
    .router("audio"),
    Route::new("WEBSOCKET", "/api/audio/speak-stream", "speak_stream_ws").router("audio"),
];

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("ELEVENLABS_API_KEY", InputType::Text, None)]
};

pub fn lookup_speak_mime_by_ext(key: &str) -> Option<&'static str> {
    match key {
        ".mp3" => Some("audio/mpeg"),
        ".ogg" | ".opus" => Some("audio/ogg"),
        ".wav" => Some("audio/wav"),
        ".flac" => Some("audio/flac"),
        _ => None,
    }
}

pub fn lookup_audio_mime_extensions(key: &str) -> Option<&'static str> {
    match key {
        "audio/aac" => Some(".aac"),
        "audio/flac" => Some(".flac"),
        "audio/m4a" | "audio/x-m4a" => Some(".m4a"),
        "audio/mp3" | "audio/mpeg" => Some(".mp3"),
        "audio/mp4" => Some(".mp4"),
        "audio/ogg" => Some(".ogg"),
        "audio/wav" | "audio/wave" | "audio/x-wav" => Some(".wav"),
        "audio/webm" | "video/webm" => Some(".webm"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Message {
        bytes,
        text,
        type_field ["type"],
    }
    Payload {
        error || "",
        file_path,
        success,
    }
}
