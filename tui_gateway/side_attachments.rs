//! Explicit attachments on the side-agent verbs. Only the files a request names
//! are read; a side verb never takes the staged queue implicitly.

use serde_json::Value;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const ATTACHMENT_LIMIT: usize = 10;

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
