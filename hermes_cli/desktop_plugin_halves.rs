//! Metadata for a regular desktop tree checked by the local staging host.
use serde_json::Value;
use std::collections::BTreeSet;

pub const TREE_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub const ROOT_LAYOUT_SKIP: [&str; 2] = [".git", "__pycache__"];

pub fn desktop_source(files: &BTreeSet<String>) -> Option<&'static str> {
    if files.contains("plugin.js") {
        Some("")
    } else if files.contains("desktop/plugin.js") {
        Some("desktop")
    } else {
        None
    }
}

pub fn digest<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record[key]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Only a complete, link-free inventory can be published. The publisher must
/// recheck the tree and size under the root writer lock before swapping it.
pub fn check_desktop_tree(
    files: &BTreeSet<String>,
    staged: &Value,
) -> Result<&'static str, &'static str> {
    let base = desktop_source(files).ok_or("missing_desktop")?;
    if staged["desktop_regular"] != true
        || staged["desktop_bytes"]
            .as_u64()
            .is_none_or(|n| n > TREE_MAX_BYTES)
        || digest(staged, "desktop_digest").is_none()
    {
        return Err("invalid_desktop_tree");
    }
    for file in files {
        let relative = if base.is_empty() {
            file.as_str()
        } else if let Some(name) = file.strip_prefix("desktop/") {
            name
        } else {
            continue;
        };
        if relative.split('/').any(|part| {
            matches!(part, "" | "." | "..")
                || part.contains(['\\', ':'])
                || part.chars().any(char::is_control)
        }) || matches!(relative, ".hermes-package.json" | ".hermes-origin.json")
        {
            return Err("invalid_desktop_tree");
        }
    }
    Ok(base)
}
