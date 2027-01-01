//! Explicit attachments on the side-agent verbs. Only the files a request names
//! are read; a side verb never takes the staged queue implicitly.

use serde_json::Value;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use crate::agent::{
    image_routing::{decide_image_input_mode, ImageMode},
    media_input::{lookup_passthrough_formats, native_input, MAX_FRAMES, MAX_INLINE_AUDIO_BYTES},
};
use crate::gateway::{
    hosted_room_attachments::encode_content_base64,
    session_controls::{invalid, text, ControlResult},
    session_ingress_media::{read_staged, restore_attachments, ATTACHMENT_LIMIT},
};
use serde_json::json;
use sha2::{Digest, Sha256};

fn admissible_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    ) || mime.starts_with("audio/")
        || mime.starts_with("video/")
}

fn entry(item: &Value) -> Option<(String, String)> {
    let map = item.as_object().filter(|m| m.len() == 2)?;
    let path = map.get("path")?.as_str().filter(|p| !p.is_empty())?;
    let mime = map.get("mime")?.as_str().filter(|m| admissible_mime(m))?;
    Some((path.to_owned(), mime.to_owned()))
}

/// `None` when absent, otherwise the `(path, mime)` entries.
pub fn parse_side_attachments(raw: &Value) -> Result<Option<Vec<(String, String)>>, String> {
    if raw.is_null() {
        return Ok(None);
    }
    raw.as_array()
        .filter(|items| !items.is_empty() && items.len() <= ATTACHMENT_LIMIT)
        .and_then(|items| items.iter().map(entry).collect::<Option<Vec<_>>>())
        .map(Some)
        .ok_or_else(|| {
            format!(
                "attachments must be 1-{ATTACHMENT_LIMIT} {{path, mime}} image/audio/video entries"
            )
        })
}

/// Each path must be one the session queued and still a readable regular file, not a symlink.
pub fn check_session_files(
    items: &[(String, String)],
    queued: &[String],
) -> Result<Vec<String>, String> {
    items
        .iter()
        .map(|(raw, _)| {
            let path = Path::new(raw);
            let name = path
                .file_name()
                .map(PathBuf::from)
                .unwrap_or_default()
                .display()
                .to_string();
            if !queued.contains(raw) {
                return Err(format!("attachment is not staged on this session: {name}"));
            }
            let info = fs::symlink_metadata(path).map_err(|e| match e.kind() {
                ErrorKind::NotFound => format!("attachment no longer exists: {name}"),
                _ => e.to_string(),
            })?;
            if !info.is_file() || fs::File::open(path).is_err() {
                return Err(format!(
                    "attachment must be a readable regular file: {name}"
                ));
            }
            Ok(raw.clone())
        })
        .collect()
}

/// Optional local media conversion supplied by the host. An unavailable
/// decoder leaves a path note instead of dropping the attachment.
pub trait LocalDecoder {
    fn wav(&self, _mime: &str, _data: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn frames(&self, _mime: &str, _data: &[u8]) -> Option<Vec<Vec<u8>>> {
        None
    }
}
impl LocalDecoder for () {}

/// Created only from an authenticated session capture.
#[derive(Default)]
pub(crate) struct Captured {
    root: PathBuf,
    record: Value,
}
impl Captured {
    pub(crate) fn new(root: &Path, record: Value) -> Self {
        Self {
            root: root.into(),
            record,
        }
    }
    pub(crate) fn files(&self) -> ControlResult<Vec<String>> {
        if self.record.is_null() {
            return Ok(vec![]);
        }
        let restored = restore_attachments(&self.root, &self.record)?;
        restored["media_urls"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|p| text(p).map(str::to_owned))
            .collect()
    }
    pub(crate) fn render(
        &self,
        prompt: &str,
        route: &Value,
        decoder: &dyn LocalDecoder,
    ) -> ControlResult {
        if self.record.is_null() {
            return Ok(json!(prompt));
        }
        let stored = &self.record["attachments_v1"];
        let files = stored["media"].as_array().ok_or_else(invalid)?;
        let types = stored["media_types"].as_array().ok_or_else(invalid)?;
        if files.len() != types.len() {
            return Err(invalid());
        }
        let mut body = Content::default();
        for (file, mime) in files.iter().zip(types) {
            let path = text(&file["path"])?;
            let digest = text(&file["sha256"])?;
            let size = file["size"].as_u64().ok_or_else(invalid)?;
            let bytes = read_staged(Path::new(path), &self.root.join(digest), size)?;
            if bytes.len() as u64 != size || format!("{:x}", Sha256::digest(&bytes)) != digest {
                return Err(invalid());
            }
            body.append(route, decoder, path, text(mime)?, &bytes);
        }
        Ok(body.finish(prompt))
    }
}

#[derive(Default)]
struct Content {
    parts: Vec<Value>,
    images: Vec<String>,
    audio: Vec<String>,
    video: Vec<String>,
}
fn image_part(mime: &str, data: &[u8]) -> Value {
    let encoded = encode_content_base64(data);
    json!({"type":"image_url","image_url":{"url":format!("data:{mime};base64,{encoded}")}})
}
fn audio_part(path: &str, mime: &str, data: &[u8], decoder: &dyn LocalDecoder) -> Option<Value> {
    let suffix = Path::new(path).extension()?.to_str()?;
    let converted;
    let (format, bytes) = if let Some(format) = lookup_passthrough_formats(&format!(".{suffix}")) {
        (format, data)
    } else {
        converted = decoder.wav(mime, data)?;
        ("wav", converted.as_slice())
    };
    if bytes.is_empty() || bytes.len() > MAX_INLINE_AUDIO_BYTES {
        return None;
    }
    Some(
        json!({"type":"input_audio","input_audio":{"data":encode_content_base64(bytes),"format":format}}),
    )
}
fn video_parts(mime: &str, data: &[u8], decoder: &dyn LocalDecoder) -> Option<Vec<Value>> {
    let frames = decoder.frames(mime, data)?;
    if frames.is_empty() || frames.len() > MAX_FRAMES {
        return None;
    }
    frames
        .iter()
        .map(|frame| {
            let mime = crate::gateway::session_ingress_media::sniff_image_mime(frame)?;
            Some(image_part(mime, frame))
        })
        .collect()
}
impl Content {
    fn append(
        &mut self,
        route: &Value,
        decoder: &dyn LocalDecoder,
        path: &str,
        mime: &str,
        bytes: &[u8],
    ) {
        if mime.starts_with("image/") {
            if decide_image_input_mode(route) == ImageMode::Native {
                self.parts.push(image_part(mime, bytes))
            } else {
                let name = Path::new(path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                self.images.push(format!("[The user attached an image: {name}]\n[Examine it with the vision_analyze tool using image_url: {path}]"))
            }
        } else if mime.starts_with("audio/") {
            if native_input("audio", route) {
                if let Some(part) = audio_part(path, mime, bytes, decoder) {
                    self.parts.push(part);
                    return;
                }
            }
            self.audio
                .push(format!("[The user attached an audio file at: {path}]"))
        } else {
            if native_input("video", route) {
                if let Some(parts) = video_parts(mime, bytes, decoder) {
                    self.parts.extend(parts);
                    return;
                }
            }
            self.video
                .push(format!("[The user attached a video at: {path}]"))
        }
    }
    fn finish(mut self, prompt: &str) -> Value {
        self.audio.extend(self.video);
        if !self.audio.is_empty() {
            self.images.push(self.audio.join("\n"))
        }
        self.images.push(prompt.to_owned());
        let text = self.images.join("\n\n");
        if self.parts.is_empty() {
            return Value::String(text);
        }
        self.parts.insert(0, json!({"type":"text","text":text}));
        Value::Array(self.parts)
    }
}
