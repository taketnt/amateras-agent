//! Stage all edits against a private copy. No files, commands, or credentials are accessed.
use super::{
    skill_ledger::{change, Change},
    skill_provenance::Origin,
    skill_usage::Usage,
    skills_hub_models::Files,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
pub type Tree = BTreeMap<String, Files>;
pub struct Plan {
    pub skills: Tree,
    pub changes: Vec<Change>,
}
fn field<'a>(op: &'a Value, key: &str) -> Result<&'a str, &'static str> {
    op[key].as_str().ok_or("missing text field")
}
pub fn plan(
    original: &Tree,
    operations: &Value,
    usage: &BTreeMap<String, Usage>,
    read: &BTreeSet<String>,
    origin: Origin,
) -> Result<Plan, &'static str> {
    let ops = operations
        .as_array()
        .filter(|s| (1..=20).contains(&s.len()))
        .ok_or("expected 1 to 20 operations")?;
    let mut skills = original.clone();
    let mut touched = BTreeSet::new();
    for op in ops {
        let name = field(op, "name")?;
        if !super::skill_linter::valid_name(name) {
            return Err("invalid skill name");
        }
        let existing = original.contains_key(name);
        super::skill_manager_guards::preflight(
            origin,
            usage.get(name).unwrap_or(&Usage::default()),
            read.contains(name),
            existing,
        )?;
        let action = field(op, "action")?;
        let allowed: &[&str] = match action {
            "create" => &["content"],
            "patch" if op.get("content").is_some() => &["content"],
            "patch" => &["old_string", "new_string"],
            "write_file" => &["file_path", "file_content"],
            "remove_file" => &["file_path"],
            _ => return Err("unsupported batch action"),
        };
        if op
            .as_object()
            .ok_or("expected operation")?
            .keys()
            .any(|k| !matches!(k.as_str(), "action" | "name") && !allowed.contains(&k.as_str()))
        {
            return Err("unexpected operation field");
        }
        if action == "create" && skills.insert(name.into(), Files::new()).is_some() {
            return Err("already exists");
        }
        let files = skills.get_mut(name).ok_or("skill not found")?;
        match action {
            "create" | "patch" if op.get("content").is_some() => {
                files.insert("SKILL.md".into(), field(op, "content")?.as_bytes().to_vec());
            }
            "patch" => {
                let old = field(op, "old_string")?;
                let new = field(op, "new_string")?;
                let raw = std::str::from_utf8(files.get("SKILL.md").ok_or("missing skill")?)
                    .map_err(|_| "invalid skill text")?;
                if old.is_empty() || raw.match_indices(old).count() != 1 {
                    return Err("ambiguous or stale patch");
                }
                files.insert("SKILL.md".into(), raw.replacen(old, new, 1).into_bytes());
            }
            "write_file" | "remove_file" => {
                let path = field(op, "file_path")?;
                if !super::skills_tool::support_path(path)
                    || !super::skill_lock::safe_relative(path)
                {
                    return Err("invalid supporting file");
                }
                if action == "write_file" {
                    files.insert(path.into(), field(op, "file_content")?.as_bytes().to_vec());
                } else if files.remove(path).is_none() {
                    return Err("file not found");
                }
            }
            _ => return Err("missing content"),
        }
        touched.insert(name);
    }
    let mut changes = Vec::new();
    for name in touched {
        let files = &skills[name];
        let checked = super::skills_hub_install::quarantine_bundle(files)?;
        if checked != *files {
            return Err("noncanonical files");
        }
        super::skill_linter::lint_content(
            name,
            std::str::from_utf8(&files["SKILL.md"]).map_err(|_| "invalid skill text")?,
            1024,
        )?;
        let baseline = original
            .get(name)
            .map(super::skills_guard::inspect)
            .transpose()?
            .unwrap_or_default();
        let findings = super::skills_guard::inspect(files)?;
        if !super::skill_manager_scan::introduced_findings(&baseline, &findings).is_empty() {
            return Err("new security finding");
        }
        changes.push(change(origin, name, original.get(name), files));
    }
    Ok(Plan { skills, changes })
}

pub const ORDERED_ADVISORY_KEYS: &[&str] = &["lint_warnings", "lint_hint"];

pub fn lookup_text_slot_owner(key: &str) -> Option<&'static str> {
    match key {
        "content" => Some("create (and a full-rewrite patch)"),
        "new_string" => Some("a targeted patch (with old_string)"),
        "file_content" => Some("write_file"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Args {
        content,
        new_string,
        old_string,
    }
}

pub const BATCH_MAX_OPS: usize = 20;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        error => "unknown error",
        success,
    }
}

crate::native::inputs::required! {
    Existing {
        path,
    }
    Op {
        action,
        file_path,
        new_string,
        old_string,
    }
    Pre {
        path,
    }
    Result {
        name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Args {
        old_string_or_new_string ["old_string", "new_string"],
    }
    Op {
        content_or_file_content ["content", "file_content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Op {
        action,
        category,
        content,
        file_content || "",
        file_path || "",
        name,
        replace_all => false,
    }
}

crate::native::inputs::checks! {
    Args {
        has_content ["content"] truthy,
        has_old_string ["old_string"] truthy,
        new_string_is_not_null ["new_string"] ne => null,
        new_string_is_null ["new_string"] eq => null,
    }
    Op {
        action_is_create ["action"] eq => "create",
    }
    Parsed {
        has_success ["success"] truthy,
    }
}

crate::native::inputs::normalized! {
    Op {
        file_path_strip ["file_path"] trim false true => "",
    }
}
