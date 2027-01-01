//! Re-home inbound attachments while preserving parallel metadata and prepared speech notes.
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
};
const DIRS: [(&str, &str); 4] = [
    ("document", "documents"),
    ("image", "images"),
    ("audio", "audio"),
    ("video", "videos"),
];
const UNAVAILABLE: &str = "unavailable in this sandbox";
pub fn observed_media_text(
    content: &str,
    metadata: &Value,
    visible: impl Fn(&str) -> bool,
) -> String {
    let media = &metadata["observed_media"];
    let (kind, prefix) = if let Some(n) = media["length"].as_u64() {
        let kind = media["kind"].as_str().unwrap_or("");
        let keep = content.chars().count().saturating_sub(n as usize);
        let authored = content.chars().take(keep).collect::<String>();
        (
            kind,
            format!(
                "{authored}[{kind} '{}'",
                media["name"].as_str().unwrap_or("")
            ),
        )
    } else {
        let Some((left, location)) = content.rsplit_once(" saved at: ") else {
            return content.into();
        };
        if !location.contains("] (not attached inline; to look at it use ") {
            return content.into();
        }
        let kind = left
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .split(" '")
            .next()
            .unwrap_or("")
            .trim_start_matches('[');
        (kind, left.into())
    };
    if let Some((_, dir)) = DIRS.iter().find(|(k, _)| *k == kind) {
        if !visible(&format!("cache/{dir}")) {
            return format!("{prefix} {UNAVAILABLE}]");
        }
    }
    content.into()
}
pub fn audio_marker(transcript: Option<&str>, visible: Option<&str>) -> String {
    let visible = visible.filter(|s| !s.is_empty());
    if let Some(tx) = transcript {
        return format!(
            "\"{tx}\"\n[User sent audio: {}]",
            visible.unwrap_or(UNAVAILABLE)
        );
    }
    let location = visible.map_or_else(|| UNAVAILABLE.into(), |v| format!("available at: {v}"));
    format!("[voice message could not be transcribed automatically; the audio is {location}]")
}
pub fn unavailable_attachment(text: &str, raw: &str) -> String {
    if raw.is_empty() {
        return text.into();
    }
    let mut out = text.to_owned();
    let path = Path::new(raw);
    if path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|v| v.to_str())
        == Some("native-inputs")
    {
        if let Some(name) = path.file_name().and_then(|v| v.to_str()) {
            let mut edits = vec![];
            for (start, _) in text.match_indices("[Replied-to ") {
                let Some((prefix, location)) = text[start..].split_once("' saved at: ") else {
                    continue;
                };
                if prefix.contains('\n') {
                    continue;
                }
                let Some((location, _)) = location.split_once(']') else {
                    continue;
                };
                if !location.contains('\n') && location.rsplit(['/', '\\']).next() == Some(name) {
                    let left = start + prefix.len() + 1;
                    edits.push(left..left + " saved at: ".len() + location.len());
                }
            }
            let mut end = out.len();
            for span in edits.into_iter().rev() {
                if span.end <= end {
                    end = span.start;
                    out.replace_range(span, " unavailable in this sandbox")
                }
            }
        }
    }
    out.replace(&format!("saved at: {raw}]"), "unavailable in this sandbox]")
        .replace(raw, UNAVAILABLE)
}
fn render(event: &mut Value, raw: &str, dest: Option<&str>, visible: Option<&str>) {
    let update = |s: &str| {
        if dest.is_none() && !s.contains(raw) {
            return format!("[File unavailable in this sandbox]\n{s}");
        }
        match visible {
            None => unavailable_attachment(s, raw),
            Some(v) => s.replace(raw, v),
        }
    };
    let text = update(event["text"].as_str().unwrap_or_default());
    event["text"] = json!(text);
    let Some(mut pending) = event["_gateway_pending_stt_text"]
        .as_str()
        .map(str::to_owned)
    else {
        return;
    };
    if let Some(clips) = event["_gateway_pending_stt_clips"].as_array_mut() {
        for clip in clips.iter_mut().filter(|v| v["path"] == raw) {
            let old = clip["note"].as_str().unwrap_or_default();
            let tx = clip["transcript"].as_str();
            if !old.is_empty() && (tx.is_some() || old.contains("the audio is ")) {
                let note = audio_marker(tx, visible);
                pending = pending.replacen(old, &note, 1);
                clip["note"] = json!(note);
            }
            clip["path"] = json!(dest.unwrap_or(raw));
        }
    }
    event["_gateway_pending_stt_text"] = json!(update(&pending));
}
pub fn destination(src: &Path, launch: &Path, active: &Path) -> Option<PathBuf> {
    if !src.is_absolute()
        || !launch.is_absolute()
        || !active.is_absolute()
        || [src, launch, active]
            .iter()
            .any(|p| p.components().any(|c| c == Component::ParentDir))
    {
        return None;
    }
    let relative = src.strip_prefix(launch).ok()?;
    for (kind, dir) in DIRS {
        let modern = Path::new("cache").join(dir);
        let legacy = PathBuf::from(format!("{kind}_cache"));
        if let Ok(rest) = relative
            .strip_prefix(&modern)
            .or_else(|_| relative.strip_prefix(&legacy))
        {
            let root = if active.join(&legacy).is_dir() && !active.join(&modern).exists() {
                legacy
            } else {
                modern
            };
            return Some(active.join(root).join(rest));
        }
    }
    relative.starts_with("cache").then(|| active.join(relative))
}
pub enum MoveResult {
    Moved,
    SourceStillAvailable,
    Unavailable,
}
/// The host checks canonical roots and performs only authorized non-overwriting moves.
pub fn rehome_inbound_media(
    event: &mut Value,
    launch: &Path,
    active: &Path,
    mut move_file: impl FnMut(&Path, &Path) -> MoveResult,
    visible: impl Fn(&str) -> Option<String>,
) {
    let Some(mut urls) = event["media_urls"].as_array().cloned() else {
        return;
    };
    let mut failed = HashSet::new();
    let mut resolved: HashMap<String, Option<String>> = HashMap::new();
    for (i, url) in urls.iter_mut().enumerate() {
        let Some(raw) = url.as_str().filter(|s| !s.is_empty()).map(str::to_owned) else {
            continue;
        };
        let dest = resolved.entry(raw.clone()).or_insert_with(|| {
            let src = Path::new(&raw);
            if launch != active {
                if let Some(dst) = destination(src, launch, active) {
                    let name = dst.to_str()?;
                    return match move_file(src, &dst) {
                        MoveResult::Moved => Some(name.into()),
                        MoveResult::SourceStillAvailable => Some(raw.clone()),
                        MoveResult::Unavailable => None,
                    };
                }
            }
            Some(raw.clone())
        });
        let shown = dest.as_deref().and_then(&visible);
        render(event, &raw, dest.as_deref(), shown.as_deref());
        if let Some(path) = dest {
            *url = json!(path)
        } else {
            failed.insert(i);
        }
    }
    event["media_urls"] = Value::Array(urls);
    if !failed.is_empty() {
        for k in [
            "media_urls",
            "media_types",
            "media_text_inlined",
            "media_filenames",
        ] {
            if let Some(items) = event[k].as_array_mut() {
                let mut i = 0;
                items.retain(|_| {
                    let keep = !failed.contains(&i);
                    i += 1;
                    keep
                })
            }
        }
    }
}
pub fn record_vision_note(
    event: &mut Value,
    message: &str,
    enriched: &str,
    images: &[String],
) -> String {
    event["_gateway_vision_note"] = enriched
        .strip_suffix(message)
        .filter(|s| !s.is_empty())
        .map_or(Value::Null, |note| json!([note, images]));
    enriched.into()
}
pub fn format_reference_value(path: &str) -> String {
    if path
        .chars()
        .any(|c| c.is_whitespace() || "()[]{}<>\"'\x60".contains(c))
    {
        for quote in ['\x60', '"', '\''] {
            if !path.contains(quote) {
                return format!("{quote}{path}{quote}");
            }
        }
    }
    path.into()
}
pub fn durable_user_text(event: &Value, text: &str, exists: impl Fn(&str) -> bool) -> String {
    let vision = &event["_gateway_vision_note"];
    let Some(note) = vision[0]
        .as_str()
        .filter(|s| !s.is_empty() && text.contains(*s))
    else {
        return text.into();
    };
    let authored = text.replacen(note, "", 1).trim_end_matches('\n').to_owned();
    let mut seen: HashSet<String> = authored.lines().map(str::to_owned).collect();
    let mut refs = vec![];
    for path in vision[1]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| exists(s))
    {
        let item = format!("@image:{}", format_reference_value(path));
        if seen.insert(item.clone()) {
            refs.push(item)
        }
    }
    if refs.is_empty() && authored.is_empty() {
        return text.into();
    }
    if !authored.is_empty() {
        refs.insert(0, authored)
    }
    refs.join("\n")
}
pub fn unprepared_user_text(
    event: &Value,
    exists: impl Fn(&str) -> bool,
    render_chips: impl FnOnce(&str) -> String,
) -> String {
    let text = render_chips(&durable_user_text(
        event,
        event["text"].as_str().unwrap_or(""),
        exists,
    ));
    let mut out = vec![];
    if !text.is_empty() {
        out.push(text.clone())
    }
    for (i, url) in event["media_urls"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(path) = url.as_str().filter(|s| !s.is_empty() && !text.contains(*s)) else {
            continue;
        };
        let mime = event["media_types"][i].as_str().unwrap_or("");
        let kind = if mime.starts_with("image/")
            || (mime.is_empty() && event["message_type"] == "photo")
        {
            "image"
        } else {
            "file"
        };
        out.push(format!("@{kind}:{}", format_reference_value(path)));
    }
    out.join("\n")
}

crate::native::inputs::required! {
    Media {
        length,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Media {
        kind,
        length,
        name,
    }
}
