//! Offline sender helpers. Slack resolution uses only the selected workspace's snapshot.
use crate::gateway::{
    platforms::base::{AUDIO_EXTS, IMAGE_EXTS, VIDEO_EXTS},
    stream_consumer_redact::redact_to_fixpoint,
};
use crate::plugins::platforms::slack::send_targets::parse_send_target;
use serde_json::Value;
use std::path::Path;

pub const DEFAULT_CAPTION_LIMIT: usize = 4096;
pub type Attachment = (String, bool);

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
pub fn media_caption_split<'a>(
    text: &'a str,
    files: &[Attachment],
    limit: usize,
) -> (Option<&'a str>, &'a str) {
    let body = text.trim();
    if let [(name, false)] = files {
        let ext = extension(name);
        let s = ext.as_str();
        if !body.is_empty()
            && body.chars().count() <= limit
            && (IMAGE_EXTS.contains(&s)
                || VIDEO_EXTS.contains(&s)
                || matches!(
                    s,
                    "pdf" | "doc" | "docx" | "txt" | "md" | "csv" | "xlsx" | "zip"
                ))
        {
            return (Some(body), "");
        }
    }
    (None, text)
}

pub fn describe_media_for_mirror(files: &[Attachment]) -> String {
    match files {
        [] => String::new(),
        [(name, voice)] => {
            let ext = extension(name);
            let s = ext.as_str();
            if *voice && matches!(s, "ogg" | "opus") {
                return "[Sent voice message]".into();
            }
            let kind = if IMAGE_EXTS.contains(&s) {
                "image"
            } else if VIDEO_EXTS.contains(&s) {
                "video"
            } else if AUDIO_EXTS.contains(&s) {
                "audio"
            } else {
                "document"
            };
            format!("[Sent {kind} attachment]")
        }
        _ => format!("[Sent {} media attachments]", files.len()),
    }
}

pub fn sanitize_error_text(detail: &str, redact: &dyn Fn(&str) -> String) -> String {
    let clean = redact_to_fixpoint(detail, redact);
    let test = clean
        .to_ascii_lowercase()
        .replace([' ', '\n', '\r', '\t', '_', '-', '"'], "");
    if [
        "token=",
        "apikey=",
        "signature=",
        "sig=",
        "bearer",
        "authorization:",
        "password=",
        "token:",
        "apikey:",
    ]
    .iter()
    .any(|s| test.contains(*s))
    {
        return "Delivery failed (sensitive details removed)".into();
    }
    clean.chars().take(900).collect()
}

pub fn resolve_slack_user_target(
    chat: &str,
    members: &[Value],
    dm_by_user: &Value,
) -> Result<String, String> {
    let id = if let Some(name) = chat.strip_prefix("user_name:") {
        let query = name.trim().trim_start_matches('@');
        if query.is_empty() {
            return Err("Missing Slack username".into());
        }
        let mut matches = members.iter().filter(|m| {
            m["deleted"] != true
                && m["is_bot"] != true
                && m["name"]
                    .as_str()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case(query))
        });
        let id = matches
            .next()
            .and_then(|m| m["id"].as_str())
            .ok_or("Slack user not found")?;
        if matches.next().is_some() {
            return Err("Ambiguous Slack username".into());
        }
        id
    } else if let Some(id) = chat.strip_prefix("user:") {
        id
    } else if chat.starts_with('U') {
        chat
    } else {
        return Ok(chat.into());
    };
    if !parse_send_target(id).is_some_and(|(s, _)| s == format!("user:{id}")) {
        return Err("Invalid Slack user".into());
    }
    let dm = dm_by_user[id]
        .as_str()
        .ok_or("No active Slack DM channel")?;
    if !dm.starts_with('D') || !parse_send_target(dm).is_some_and(|(s, t)| s == dm && t.is_none()) {
        return Err("Invalid Slack DM channel".into());
    }
    Ok(dm.into())
}

crate::native::failure::named! {
    SharedBotTargetRefused: ["PermissionError", "OSError", "Exception"],
}

pub fn matches_video_exts(value: &str) -> bool {
    matches!(value, ".mp4" | ".mov" | ".avi" | ".mkv" | ".webm" | ".3gp")
}

pub fn matches_image_exts(value: &str) -> bool {
    matches!(value, ".jpg" | ".jpeg" | ".png" | ".webp" | ".gif")
}

pub fn matches_audio_exts(value: &str) -> bool {
    matches!(
        value,
        ".ogg" | ".opus" | ".mp3" | ".m2a" | ".wav" | ".m4a" | ".flac"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        error => "unknown",
        members => [],
        ok,
        response_metadata || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Opened {
        channel || {},
        error => "unknown",
        ok,
    }
}

crate::native::inputs::checks! {
    Data {
        has_ok ["ok"] truthy,
    }
    Opened {
        has_ok ["ok"] truthy,
    }
}
