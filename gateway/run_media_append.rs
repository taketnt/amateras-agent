//! Select fresh media tags only from the matching tool call. No attachment delivery.
use super::media_repair::tool_name_by_call_id;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
fn generated_fields(name: &str) -> &'static [&'static str] {
    match name {
        "image_generate" => &["host_image", "image", "agent_visible_image"],
        "video_generate" => &["video"],
        _ => &[],
    }
}
pub fn json_payload_media_paths(name: &str, content: &str) -> Vec<String> {
    let Ok(payload) = serde_json::from_str::<Value>(content) else {
        return vec![];
    };
    if payload["success"] != true {
        return vec![];
    }
    generated_fields(name)
        .iter()
        .filter_map(|&k| {
            payload[k]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        })
        .collect()
}
fn media_path(path: &str) -> bool {
    let b = path.as_bytes();
    if !(path.starts_with('/')
        || path.starts_with("~/")
        || (b.len() > 2
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'/' | b'\\')))
    {
        return false;
    }
    if path.chars().any(char::is_control) || path.contains("MEDIA:") {
        return false;
    }
    let Some((name, ext)) = path.rsplit_once('.') else {
        return false;
    };
    !name.ends_with(['/', '\\'])
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "mp4"
                | "mov"
                | "avi"
                | "mkv"
                | "webm"
                | "ogg"
                | "opus"
                | "mp3"
                | "wav"
                | "m4a"
                | "flac"
                | "epub"
                | "pdf"
                | "zip"
                | "rar"
                | "7z"
                | "doc"
                | "docx"
                | "xls"
                | "xlsx"
                | "ppt"
                | "pptx"
                | "txt"
                | "csv"
                | "apk"
                | "ipa"
        )
}
fn tool_paths(content: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let upper = content.to_ascii_uppercase();
    for (i, _) in upper.match_indices("MEDIA:") {
        let raw = content[i + 6..]
            .split(char::is_whitespace)
            .next()
            .unwrap_or_default();
        let path = raw.trim_end_matches(['"', ',', '}', ')', ']', '\'', '.', ':', ';', '\x60']);
        if media_path(path) {
            paths.push(path.to_owned())
        }
    }
    paths
}
fn tool<'a>(msg: &Value, names: &'a HashMap<String, String>) -> Option<&'a str> {
    let id = msg["tool_call_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .or_else(|| msg["call_id"].as_str())?;
    names.get(id).map(String::as_str)
}
pub fn collect_history_media_paths(
    history: &[Value],
    extract: impl Fn(&str) -> Vec<String>,
) -> HashSet<String> {
    let names = tool_name_by_call_id(history);
    let mut paths = HashSet::new();
    for msg in history {
        let Some(role @ ("assistant" | "tool" | "function")) = msg["role"].as_str() else {
            continue;
        };
        let Some(content) = msg["content"].as_str() else {
            continue;
        };
        let name = tool(msg, &names).unwrap_or("");
        if role != "assistant" && !generated_fields(name).is_empty() {
            paths.extend(json_payload_media_paths(name, content).into_iter().take(1));
        } else if content.contains("MEDIA:") {
            paths.extend(tool_paths(content));
            paths.extend(extract(content));
        }
    }
    paths
}
pub fn collect_auto_append_media_tags(
    messages: &[Value],
    offset: usize,
    history: &HashSet<String>,
    approved_path: impl Fn(&str) -> bool,
) -> (Vec<String>, bool) {
    let turn = messages.get(offset..).unwrap_or(messages);
    let names = tool_name_by_call_id(turn);
    let mut tags = vec![];
    let mut voice = false;
    for msg in turn
        .iter()
        .filter(|v| v["role"] == "tool" || v["role"] == "function")
    {
        let Some(name) = tool(msg, &names) else {
            continue;
        };
        let Some(content) = msg["content"].as_str() else {
            continue;
        };
        if !generated_fields(name).is_empty() {
            if let Some(path) = json_payload_media_paths(name, content)
                .into_iter()
                .find(|p| media_path(p) && !history.contains(p) && approved_path(p))
            {
                tags.push(format!("MEDIA:{path}"))
            }
        } else if matches!(name, "text_to_speech" | "text_to_speech_tool")
            && content.contains("MEDIA:")
        {
            for path in tool_paths(content) {
                if !history.contains(&path) && approved_path(&path) {
                    tags.push(format!("MEDIA:{path}"))
                }
            }
            voice |= content.contains("[[audio_as_voice]]")
        }
    }
    (tags, voice)
}

crate::native::inputs::fields! {
    Msg {
        call_id || "",
        role,
        tool_call_id,
    }
    Payload {
        success,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Msg {
        tool_call_id_or_call_id ["tool_call_id", "call_id"],
    }
}
