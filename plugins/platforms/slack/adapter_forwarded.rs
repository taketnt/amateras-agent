//! Preserve attribution when Slack repeats files in an event and its forwards.
use serde_json::Value;
use std::collections::HashSet;

pub fn is_forward(att: &Value) -> bool {
    att["is_share"] == true
}

pub fn is_linked_message(att: &Value, bot_ids: &HashSet<String>) -> bool {
    !is_forward(att)
        && att["is_msg_unfurl"] == true
        && att["author_id"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && !bot_ids.contains(s))
}

pub(super) fn objects(values: &Value) -> impl Iterator<Item = &Value> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item.is_object())
}

pub(super) fn file_id(file: &Value) -> Option<&str> {
    file["id"].as_str().filter(|s| !s.is_empty())
}

pub fn files_with_forwarded<'a>(files: &'a Value, attachments: &'a Value) -> Vec<&'a Value> {
    let mut merged: Vec<_> = objects(files).collect();
    let mut seen: HashSet<_> = merged.iter().filter_map(|file| file_id(file)).collect();
    for file in objects(attachments)
        .filter(|a| is_forward(a))
        .flat_map(|a| objects(&a["files"]))
    {
        if file_id(file).is_none_or(|id| seen.insert(id)) {
            merged.push(file)
        }
    }
    merged
}

fn inline(s: &str) -> String {
    s.split(['\n', '\r', '[', ']'])
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned()
}
pub fn slack_file_marker(file: &Value) -> String {
    let name = inline(
        ["name", "title", "id"]
            .iter()
            .find_map(|k| file[k].as_str().filter(|s| !s.is_empty()))
            .unwrap_or("file"),
    );
    let name = if name.is_empty() { "file" } else { &name };
    let mime = inline(file["mimetype"].as_str().unwrap_or_default());
    match mime.split_once('/') {
        Some((kind @ ("image" | "video" | "audio"), _)) => format!("[{kind}: {name}]"),
        _ if !mime.is_empty() => format!("[file: {name} ({mime})]"),
        _ => format!("[file: {name}]"),
    }
}

pub fn lookup_entities(key: &str) -> Option<&'static str> {
    match key {
        "&lt;" => Some("<"),
        "&gt;" => Some(">"),
        "&amp;" => Some("&"),
        _ => None,
    }
}

pub const ORDERED_FILE_URL_KEYS: &[&str] = &["url_private_download", "url_private"];

crate::native::inputs::fields! {
    Message {
        blocks,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        elements || [],
        fields || [],
        text,
        type_field ["type"],
    }
    Entry {
        message,
    }
}

pub const SLACK_FORWARDS_MAX_CHARS: usize = 8000;
pub const DEDUPE_MIN_CHARS: usize = 20;

crate::native::inputs::required! {
    Att {
        blocks,
        channel_id,
        channel_name,
        ts,
    }
    Message {
        blocks,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    FileObj {
        name_or_title_or_id ["name", "title", "id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Att {
        blocks,
        channel_id,
        channel_name,
        fallback || "",
        is_msg_unfurl,
        is_share,
        message_blocks || [],
        text || "",
        ts,
    }
    FileObj {
        id || "file",
        mimetype || "",
        name,
        title,
    }
}

crate::native::inputs::checks! {
    Att {
        has_channel_id ["channel_id"] truthy,
        has_ts ["ts"] truthy,
    }
}

crate::native::inputs::normalized! {
    Att {
        fallback_strip ["fallback"] trim true true => "",
    }
}
