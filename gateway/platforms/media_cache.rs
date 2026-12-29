//! MIME routing. Storage is provided by the profile-local cache owner.
use super::base_image_sniff::looks_like_image;
use std::collections::BTreeMap;
pub const DEFAULT_MIME_TO_EXT: &[(&str, &str)] = &[
    ("image/jpeg", ".jpg"),
    ("image/png", ".png"),
    ("image/gif", ".gif"),
    ("image/webp", ".webp"),
    ("audio/ogg", ".ogg"),
    ("audio/x-opus+ogg", ".ogg"),
    ("audio/opus", ".ogg"),
    ("audio/mpeg", ".mp3"),
    ("audio/mp3", ".mp3"),
    ("audio/wav", ".wav"),
    ("audio/mp4", ".m4a"),
    ("audio/x-m4a", ".m4a"),
    ("audio/aac", ".aac"),
    ("video/mp4", ".mp4"),
    ("application/pdf", ".pdf"),
    ("application/zip", ".zip"),
];
fn normalize(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}
pub fn ext_for_mime(
    mime: &str,
    overrides: &BTreeMap<String, String>,
    defaults: bool,
    guess: bool,
    fallback: Option<&str>,
) -> Option<String> {
    let key = normalize(mime);
    if !key.is_empty() {
        if let Some(ext) = overrides.get(&key).filter(|v| !v.is_empty()) {
            return Some(ext.clone());
        }
        if defaults {
            if let Some((_, ext)) = DEFAULT_MIME_TO_EXT.iter().find(|(k, _)| *k == key) {
                return Some((*ext).into());
            }
        }
        if guess {
            let ext = match key.as_str() {
                "text/plain" => ".txt",
                "text/csv" => ".csv",
                "application/json" => ".json",
                "image/avif" => ".avif",
                "image/heic" => ".heic",
                "video/webm" => ".webm",
                "audio/flac" => ".flac",
                "audio/webm" => ".weba",
                "text/html" => ".html",
                "application/octet-stream" => ".bin",
                _ => "",
            };
            if !ext.is_empty() {
                return Some(ext.into());
            }
        }
    }
    fallback.map(str::to_owned)
}
pub fn mime_for_ext(ext: &str, overrides: &BTreeMap<String, String>, fallback: &str) -> String {
    let ext = ext.trim().to_ascii_lowercase();
    if let Some(v) = overrides.get(&ext).filter(|v| !v.is_empty()) {
        return v.clone();
    }
    if ext == ".jpeg" {
        return "image/jpeg".into();
    }
    DEFAULT_MIME_TO_EXT
        .iter()
        .find(|(_, e)| *e == ext)
        .map(|(k, _)| *k)
        .unwrap_or(fallback)
        .into()
}
pub trait Cache {
    fn store_unique(&self, kind: &str, data: &[u8], name_or_suffix: &str)
        -> Result<String, String>;
}
pub fn cache_media_bytes(
    cache: &dyn Cache,
    data: &[u8],
    mime: &str,
    filename: &str,
    hint: Option<&str>,
    overrides: &BTreeMap<String, String>,
    limit: usize,
) -> Result<String, String> {
    if data.is_empty() || data.len() > limit {
        return Err("invalid attachment size".into());
    }
    let primary = normalize(mime);
    let kind = hint.unwrap_or(if primary.starts_with("image/") {
        "image"
    } else if primary.starts_with("audio/") {
        "audio"
    } else {
        "document"
    });
    let fallback = match kind {
        "image" if !looks_like_image(data) => return Err("invalid image".into()),
        "image" => ".jpg",
        "audio" => ".ogg",
        "document" => ".bin",
        _ => return Err("invalid media category".into()),
    };
    let ext = ext_for_mime(&primary, overrides, true, true, Some(fallback))
        .unwrap_or_else(|| fallback.into());
    if !ext
        .strip_prefix('.')
        .is_some_and(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err("invalid extension".into());
    }
    let name = if kind == "document" && !filename.is_empty() {
        filename
    } else {
        &ext
    };
    if name.contains(['/', '\\', ':'])
        || matches!(name, "." | "..")
        || name.chars().any(char::is_control)
    {
        return Err("invalid attachment name".into());
    }
    cache.store_unique(kind, data, name)
}
