//! Reference discovery only. A candidate is never permission to delete a file.
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Component, Path},
};

pub const HOSTED_DOCUMENT_LINE: &str = "\n[Shared attachment] file: ";
pub const SPILLOVER_SUBDIR: &str = "cache/spillover";
pub const PRUNED_SUBDIR: &str = "cache/pruned";
pub const ARCHIVE_POINTER_MARKERS: [&str; 2] = ["spillover", "cache/pruned/"];

fn lower_hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn api_image(name: &str) -> bool {
    name.strip_prefix("api_")
        .and_then(|s| s.split_once('.'))
        .is_some_and(|(id, ext)| lower_hex(id, 32) && matches!(ext, "png" | "jpg" | "gif" | "webp"))
}
pub fn hosted_document_references(
    request_id: &str,
    payload: &Value,
    media_root: &Path,
) -> Vec<Value> {
    let mut refs = Vec::new();
    if !request_id.starts_with("hosted:") {
        return refs;
    }
    let mut text = payload["text"].as_str().unwrap_or_default();
    while let Some((_, rest)) = text.split_once(HOSTED_DOCUMENT_LINE) {
        let Some((value, next)) = rest.split_once('\n') else {
            break;
        };
        text = if value.is_empty() { rest } else { next };
        let path = Path::new(value);
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            continue;
        }
        let Some(parent) = path.parent() else {
            continue;
        };
        if parent.parent() != Some(media_root) {
            continue;
        }
        let Some(digest) = parent.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if lower_hex(digest, 64)
            && path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| !api_image(s))
        {
            refs.push(json!({"path":value,"sha256":digest}));
        }
    }
    refs
}

pub fn admission_media_references(payload: &Value) -> Vec<Value> {
    ["attachments_v1", "native_text_v1"]
        .iter()
        .filter_map(|k| payload[*k]["media"].as_array())
        .flatten()
        .cloned()
        .collect()
}

fn collect_names(text: &str, marker: &str, subdir: &str, refs: &mut HashSet<String>) {
    let mut rest = text;
    while let Some((_, suffix)) = rest.split_once(marker) {
        rest = suffix;
        if subdir == SPILLOVER_SUBDIR {
            if let Some(tail) = rest.strip_prefix('/') {
                rest = tail;
            } else if rest.starts_with('\\') {
                rest = rest.trim_start_matches('\\');
            } else {
                continue;
            }
        }
        let len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || b"_.-".contains(b))
            .count();
        let name = &rest[..len];
        if !matches!(name, "" | "." | "..") {
            refs.insert(format!("{subdir}/{name}"));
        }
        rest = &rest[len..];
    }
}
pub fn archive_refs_in_text(texts: &[&str]) -> HashSet<String> {
    let mut refs = HashSet::new();
    for text in texts {
        collect_names(
            text,
            ARCHIVE_POINTER_MARKERS[0],
            SPILLOVER_SUBDIR,
            &mut refs,
        );
        collect_names(text, ARCHIVE_POINTER_MARKERS[1], PRUNED_SUBDIR, &mut refs);
    }
    refs
}
pub fn retirement_candidates_in_text(texts: &[&str]) -> HashSet<String> {
    archive_refs_in_text(texts)
        .into_iter()
        .map(|r| r.trim_start_matches("cache/spillover/").to_owned())
        .collect()
}
pub fn spillover_names_in_text(texts: &[&str]) -> HashSet<String> {
    archive_refs_in_text(texts)
        .into_iter()
        .filter_map(|r| r.strip_prefix("cache/spillover/").map(str::to_owned))
        .collect()
}

crate::native::patterns::compiled!(
    API_IMAGE_NAME_PATTERN,
    r#"\A(?:api_[0-9a-f]{32}\.(png|jpg|gif|webp))\z"#
);

crate::native::patterns::compiled!(SHA256_NAME_PATTERN, r#"\A(?:[0-9a-f]{64})\z"#);

crate::native::inputs::fields! {
    Payload {
        attachments_v1 => {},
        native_text_v1 => {},
        text,
    }
}

crate::native::inputs::required! {
    Payload {
        text,
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn archive_components() {
        let texts = [r"spillover\\a.md spillover/a.md cache/pruned/b.txt spillover/.."];
        assert_eq!(
            spillover_names_in_text(&texts),
            HashSet::from(["a.md".into()])
        );
        assert_eq!(
            retirement_candidates_in_text(&texts),
            HashSet::from(["a.md".into(), "cache/pruned/b.txt".into()])
        );
    }
}
