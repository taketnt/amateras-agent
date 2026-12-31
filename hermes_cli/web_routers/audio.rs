use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new("POST", "/api/audio/transcribe", "transcribe_audio_upload")
            .body("AudioTranscriptionRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/audio/voice-config", "get_client_voice_config")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "GET",
            "/api/audio/voice-live/status",
            "get_voice_live_status",
        )
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/audio/voice-live/session",
            "create_voice_live_session",
        )
        .body("VoiceLiveSessionRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "POST",
            "/api/audio/voice-live/release",
            "release_voice_live_session",
        )
        .body("VoiceLiveReleaseRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "GET",
            "/api/audio/voice-live/gemini/models",
            "get_gemini_live_models",
        )
        .params(&[
            Param::new("include_all", Kind::Bool, false),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new(
            "GET",
            "/api/audio/elevenlabs/voices",
            "get_elevenlabs_voices",
        )
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/audio/speak", "speak_text")
            .body("TTSSpeakRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/audio/tts-lease", "tts_lease")
            .body("TTSLeaseRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/audio/stt-lease", "stt_lease")
            .body("STTLeaseRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "WEBSOCKET",
            "/api/audio/transcribe-stream",
            "transcribe_stream_ws",
        ),
        Route::new("WEBSOCKET", "/api/audio/speak-stream", "speak_stream_ws"),
    ];
