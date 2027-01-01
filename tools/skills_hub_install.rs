use super::{
    skill_lock::safe_relative,
    skills_hub_models::{is_bytecode_path, Files},
};
use std::collections::BTreeSet;
/// Validate archive paths before any write. Ignore supplier-provided local provenance.
pub fn quarantine_bundle(files: &Files) -> Result<Files, &'static str> {
    if files.len() > 1024 {
        return Err("too many files");
    }
    let mut seen = BTreeSet::new();
    let mut clean = Files::new();
    let mut size = 0usize;
    for (path, bytes) in files {
        let path = path.replace('\\', "/");
        if path == ".amateras-catalog.json" {
            continue;
        }
        if !safe_relative(&path) || is_bytecode_path(&path) || !seen.insert(path.to_lowercase()) {
            return Err("unsafe or duplicate file");
        }
        size = size.checked_add(bytes.len()).ok_or("size overflow")?;
        if size > 16 * 1024 * 1024 {
            return Err("oversized bundle");
        }
        clean.insert(path, bytes.clone());
    }
    for name in &seen {
        for (at, _) in name.match_indices('/') {
            if seen.contains(&name[..at]) {
                return Err("file also used as directory");
            }
        }
    }
    if !clean.contains_key("SKILL.md") {
        return Err("missing SKILL.md");
    }
    Ok(clean)
}
pub fn bundle_content_hash(files: &Files) -> Result<String, &'static str> {
    Ok(super::skills_guard::content_hash(&quarantine_bundle(
        files,
    )?))
}

pub fn lookup_source_id_aliases(key: &str) -> Option<&'static str> {
    match key {
        "skills.sh" => Some("skills-sh"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        content_hash => "",
        identifier => "",
        install_path => "",
        metadata || {},
        source => "",
    }
}

pub const INSTALL_LOCK_TIMEOUT_S: f64 = 600.0;

crate::native::inputs::required! {
    Entry {
        install_path,
        source,
        trust_level,
    }
    Row {
        name,
    }
}
