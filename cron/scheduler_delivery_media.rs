//! Route only attachments that passed the adapter's local path policy.
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaMethod {
    Voice,
    Video,
    ImageFile,
    Document,
}
impl MediaMethod {
    pub fn path_kw(self) -> &'static str {
        match self {
            Self::Voice => "audio_path",
            Self::Video => "video_path",
            Self::ImageFile => "image_path",
            Self::Document => "file_path",
        }
    }
}
pub fn media_method(path: &Path, force_document: bool, send_audio: bool) -> MediaMethod {
    if send_audio {
        return MediaMethod::Voice;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mov" | "avi" | "mkv" | "webm" | "3gp" => MediaMethod::Video,
        "jpg" | "jpeg" | "png" | "webp" | "gif" if !force_document => MediaMethod::ImageFile,
        _ => MediaMethod::Document,
    }
}
pub enum MediaResult {
    Sent,
    Ambiguous,
    Unavailable,
    Failed(String),
    TimedOut,
}
pub struct MediaRequest<'a> {
    pub chat_id: &'a str,
    pub metadata: Option<&'a Value>,
    pub method: MediaMethod,
    pub is_voice: bool,
    pub timeout: Duration,
}
pub trait MediaAdapter {
    type Pinned;
    fn validate_and_pin(&self, path: &Path) -> Option<Self::Pinned>;
    fn pinned_path<'a>(&self, file: &'a Self::Pinned) -> &'a Path;
    fn send_audio(&self, path: &Path, is_voice: bool) -> bool;
    fn timeout(&self, path: &Path) -> Duration;
    /// The adapter must cancel a timed-out send before returning TimedOut.
    fn send_pinned(&self, file: &Self::Pinned, request: MediaRequest<'_>) -> MediaResult;
}
pub fn send_media_via_adapter<A: MediaAdapter>(
    adapter: &A,
    chat_id: &str,
    files: &[(&Path, bool)],
    metadata: Option<&Value>,
    job: &mut Value,
    force_document: bool,
) -> Vec<String> {
    let mut errors = Vec::new();
    for &(path, voice) in files {
        let Some(pin) = adapter.validate_and_pin(path) else {
            errors.push(format!(
                "attachment dropped by media path policy: {}",
                path.display()
            ));
            continue;
        };
        let path = adapter.pinned_path(&pin);
        let method = media_method(path, force_document, adapter.send_audio(path, voice));
        let request = MediaRequest {
            chat_id,
            metadata,
            method,
            is_voice: method == MediaMethod::Voice && voice,
            timeout: adapter.timeout(path),
        };
        match adapter.send_pinned(&pin, request) {
            MediaResult::Sent => {}
            MediaResult::Ambiguous => {
                if let Some(m) = job.as_object_mut() {
                    m.insert("_media_ack_lost".into(), json!(true));
                }
            }
            MediaResult::Unavailable => {
                errors.push(format!(
                    "cannot send media {}: gateway loop unavailable",
                    path.display()
                ));
                break;
            }
            MediaResult::Failed(msg) => {
                errors.push(format!("media send failed for {}: {msg}", path.display()))
            }
            MediaResult::TimedOut => errors.push(format!(
                "failed to send media {}: TimeoutError",
                path.display()
            )),
        }
    }
    errors
}
pub fn matches_video_exts(value: &str) -> bool {
    matches!(value, ".mp4" | ".mov" | ".avi" | ".mkv" | ".webm" | ".3gp")
}

pub fn matches_image_exts(value: &str) -> bool {
    matches!(value, ".jpg" | ".jpeg" | ".png" | ".webp" | ".gif")
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        ambiguous,
    }
}

crate::native::inputs::assign! {
    Job {
        set_media_ack_lost ["_media_ack_lost"] => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_override_only_applies_to_images() {
        for (name, force, audio, kind) in [
            ("a.GIF", false, false, MediaMethod::ImageFile),
            ("v.mov", true, false, MediaMethod::Video),
            ("a.png", true, false, MediaMethod::Document),
            ("v.ogg", false, true, MediaMethod::Voice),
        ] {
            assert_eq!(media_method(Path::new(name), force, audio), kind)
        }
    }
}
