//! Reference discovery only. A candidate is never permission to delete a file.
use crate::native::pyre::{self, pattern};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Component, Path},
};

pub const HOSTED_DOCUMENT_LINE: &str = "\n[Shared attachment] file: ";
pub const SPILLOVER_SUBDIR: &str = "cache/spillover";
pub const PRUNED_SUBDIR: &str = "cache/pruned";
pub const ARCHIVE_POINTER_MARKERS: [&str; 2] = ["spillover", "cache/pruned/"];

pattern!(API_IMAGE_NAME, r"api_[0-9a-f]{32}\.(png|jpg|gif|webp)");
pattern!(SHA256_NAME, r"[0-9a-f]{64}");
pattern!(
    HOSTED_DOCUMENT_RE,
    format!("{}([^\n]+)\n", pyre::escape(HOSTED_DOCUMENT_LINE))
);
pattern!(SPILLOVER_NAME_RE, r"spillover(?:/|\\+)([A-Za-z0-9_.-]+)");
pattern!(PRUNED_NAME_RE, r"cache/pruned/([A-Za-z0-9_.-]+)");

/// `_ARCHIVE_NAME_RES`: each archive subdir with the pattern of the names that point into it.
fn archive_name_res() -> [(&'static str, &'static pyre::Pattern); 2] {
    [
        (SPILLOVER_SUBDIR, &SPILLOVER_NAME_RE),
        (PRUNED_SUBDIR, &PRUNED_NAME_RE),
    ]
}
pub fn hosted_document_references(
    request_id: &str,
    payload: &Value,
    media_root: &Path,
) -> Vec<Value> {
    let mut references = Vec::new();
    let Some(text) = payload["text"]
        .as_str()
        .filter(|_| request_id.starts_with("hosted:"))
    else {
        return references;
    };
    for found in HOSTED_DOCUMENT_RE.finditer(text) {
        let value = found.group(1).unwrap_or_default();
        let path = Path::new(value);
        // Safer than upstream: a `..` component never names a retained document.
        if path.components().any(|c| c == Component::ParentDir) {
            continue;
        }
        let name = path.file_name();
        let parent = path.parent();
        let digest = parent.and_then(Path::file_name).and_then(|s| s.to_str());
        if path.is_absolute()
            && parent.and_then(Path::parent) == Some(media_root)
            && digest.is_some_and(|d| SHA256_NAME.is_full(d))
            && name
                .and_then(|n| n.to_str())
                .is_some_and(|n| !API_IMAGE_NAME.is_full(n))
        {
            references.push(json!({"path": value, "sha256": digest}));
        }
    }
    references
}

pub fn admission_media_references(payload: &Value) -> Vec<Value> {
    ["attachments_v1", "native_text_v1"]
        .iter()
        .filter_map(|k| payload[*k]["media"].as_array())
        .flatten()
        .cloned()
        .collect()
}

pub fn archive_refs_in_text(texts: &[&str]) -> HashSet<String> {
    let mut refs = HashSet::new();
    for text in texts {
        for (subdir, pattern) in archive_name_res() {
            refs.extend(
                pattern
                    .finditer(text)
                    .iter()
                    .filter_map(|m| m.group(1))
                    // Safer than upstream: `.` and `..` never name an archive.
                    .filter(|name| !matches!(*name, "." | ".."))
                    .map(|name| format!("{subdir}/{name}")),
            );
        }
    }
    refs
}
pub fn retirement_candidates_in_text(texts: &[&str]) -> HashSet<String> {
    archive_refs_in_text(texts)
        .into_iter()
        .map(|r| {
            r.strip_prefix("cache/spillover/")
                .map_or(r.clone(), str::to_owned)
        })
        .collect()
}
pub fn spillover_names_in_text(texts: &[&str]) -> HashSet<String> {
    archive_refs_in_text(texts)
        .into_iter()
        .filter_map(|r| r.strip_prefix("cache/spillover/").map(str::to_owned))
        .collect()
}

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
        // Upstream keeps `.` and `..`; the port drops them (safer).
        let texts = [r"spillover\\a.md spillover/a.md cache/pruned/b.txt spillover/.. spillover:x"];
        assert_eq!(
            spillover_names_in_text(&texts),
            HashSet::from(["a.md".into()])
        );
        assert_eq!(
            retirement_candidates_in_text(&texts),
            HashSet::from(["a.md".into(), "cache/pruned/b.txt".into()])
        );
    }

    #[test]
    fn hosted_documents_are_content_addressed_under_the_root() {
        let sha = "a".repeat(64);
        let api = format!("api_{}.png", "b".repeat(32));
        let line = HOSTED_DOCUMENT_LINE;
        let text = format!(
            "x{line}/m/{sha}/doc.pdf\n{line}/m/{sha}/{api}\n{line}/m/{sha}/..\n{line}rel/{sha}/d\n{line}\n"
        );
        let payload = json!({ "text": text });
        assert_eq!(
            hosted_document_references("hosted:1", &payload, Path::new("/m")),
            [json!({"path": format!("/m/{sha}/doc.pdf"), "sha256": sha}),]
        );
        assert!(hosted_document_references("api:1", &payload, Path::new("/m")).is_empty());
        assert!(
            hosted_document_references("hosted:1", &json!({"text": 1}), Path::new("/m")).is_empty()
        );
    }
}
