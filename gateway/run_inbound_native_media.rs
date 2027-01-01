//! Route prepared audio and video inputs without invoking converters or providers.
pub use super::session_ingress_media::restore_native_media;
use super::{bot_peer_notices::automatic_notices_allowed, session_state::SessionState};
use serde_json::{json, Value};
use std::collections::HashMap;
pub type Media = HashMap<String, Value>;
pub struct SessionRoute {
    pub provider: String,
    pub model: String,
    pub requested_provider: String,
    pub api_mode: String,
}
pub fn session_route(
    model: &str,
    runtime: &Value,
    default_provider: &str,
    default_model: &str,
) -> SessionRoute {
    let field = |key: &str| runtime[key].as_str().unwrap_or_default().trim();
    let provider = field("provider");
    SessionRoute {
        provider: if provider.is_empty() {
            default_provider
        } else {
            provider
        }
        .to_owned(),
        model: if model.trim().is_empty() {
            default_model
        } else {
            model.trim()
        }
        .to_owned(),
        requested_provider: field("requested_provider").into(),
        api_mode: field("api_mode").into(),
    }
}
#[derive(Default, Clone, Copy)]
pub struct InputModes {
    pub audio: bool,
    pub video: bool,
}
pub fn decide_media_input_modes(
    route: &SessionRoute,
    mode: impl Fn(&str, &SessionRoute) -> Option<String>,
) -> InputModes {
    match (mode("audio", route), mode("video", route)) {
        (Some(audio), Some(video)) => InputModes {
            audio: audio == "native",
            video: video == "native",
        },
        _ => InputModes::default(),
    }
}
pub fn settle_video_kind(
    mut audio: Vec<String>,
    videos: Vec<String>,
    audio_only: impl Fn(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    let mut video = vec![];
    for path in videos {
        if audio_only(&path) {
            audio.push(path)
        } else {
            video.push(path)
        }
    }
    (audio, video)
}
pub fn route_inbound_native_media(
    state: &mut SessionState,
    mut audio: Vec<String>,
    mut video: Vec<String>,
    modes: InputModes,
) -> (Vec<String>, Vec<String>) {
    let native_audio = if modes.audio {
        std::mem::take(&mut audio)
    } else {
        vec![]
    };
    let native_video = if modes.video {
        std::mem::take(&mut video)
    } else {
        vec![]
    };
    if !native_audio.is_empty() || !native_video.is_empty() {
        state.persistent.native_media = HashMap::from([
            ("audio".into(), json!(native_audio)),
            ("video".into(), json!(native_video)),
            ("video_audio".into(), json!(modes.audio)),
        ]);
    }
    (audio, video)
}
pub fn consume_native_media(state: &mut SessionState) -> Media {
    std::mem::take(&mut state.persistent.native_media)
}
pub struct PreparedParts {
    pub parts: Vec<Value>,
    pub skipped: Vec<(String, String)>,
}
pub struct RunContent {
    pub content: Value,
    pub notice: Option<String>,
}
/// Consume only locally prepared wire parts. A notice is returned for the host's delivery policy.
pub fn native_media_run_content(
    source: &Value,
    message: &str,
    media: &Media,
    prepared: Option<PreparedParts>,
    visible: impl Fn(&str) -> Option<String>,
) -> RunContent {
    let paths = |kind: &str| {
        media
            .get(kind)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
    };
    let audio = paths("audio");
    let video = paths("video");
    let PreparedParts { mut parts, skipped } = prepared.unwrap_or_else(|| PreparedParts {
        parts: vec![],
        skipped: audio
            .iter()
            .chain(&video)
            .map(|p| ((*p).to_string(), "it could not be prepared".to_owned()))
            .collect(),
    });
    let mut text = message.to_string();
    let mut notes = vec![];
    let mut failures = vec![];
    for (path, reason) in skipped {
        let kind = if audio.contains(&path.as_str()) {
            "an audio file attachment"
        } else if video.contains(&path.as_str()) {
            "a video attachment"
        } else {
            continue;
        };
        let name = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("file")
            .replace(['\n', '\r'], " ");
        let location = visible(&path).map_or_else(
            || "File unavailable in this sandbox.".to_owned(),
            |p| format!("It is saved at: {p}. Its content is not inlined here."),
        );
        notes.push(format!("[The user sent {kind}: '{name}'. {location}]"));
        failures.push(format!("{name}: {reason}"));
    }
    let mut notice = None;
    if !failures.is_empty() {
        let note = format!(
            "{}\n[Not attached natively: {}]",
            notes.join("\n\n"),
            failures.join("; ")
        );
        if let Some(first) = parts.first_mut().filter(|v| v["type"] == "text") {
            let updated = format!("{note}\n\n{}", first["text"].as_str().unwrap_or(message));
            first["text"] = json!(updated);
        }
        text = format!("{note}\n\n{text}");
        if automatic_notices_allowed(source) {
            notice = Some(format!(
                "⚠️ Could not attach this to the model directly:\n• {}",
                failures.join("\n• ")
            ))
        }
    }
    let inline = parts
        .iter()
        .any(|p| matches!(p["type"].as_str(), Some("image_url" | "input_audio")));
    RunContent {
        content: if inline {
            Value::Array(parts)
        } else {
            Value::String(text)
        },
        notice,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Media {
        audio,
        video,
        video_audio => true,
    }
}
