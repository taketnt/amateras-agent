//! Review memory and skill writes before mutation. The host must supply a
//! trusted profile directory and a human-only prompt, never a model reply.
use super::{context::ApprovalContext, gate::Choice, preapproved};
use crate::utils::atomic_rename::publish_file_exclusive;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub const MEMORY: &str = "memory";
pub const SKILLS: &str = "skills";
pub const CONFIG_KEY: &str = "write_approval";
const MAX_RECORD: u64 = 16 * 1024 * 1024;
fn valid_subsystem(s: &str) -> bool {
    matches!(s, MEMORY | SKILLS)
}
pub fn write_approval_enabled(config: &Value, subsystem: &str) -> Option<bool> {
    if !valid_subsystem(subsystem) {
        return None;
    }
    match config.get(subsystem)?.get(CONFIG_KEY)? {
        Value::Bool(v) => Some(*v),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "on" | "true" | "yes" | "1" | "approve" | "enabled" => Some(true),
            "off" | "false" | "no" | "0" | "disabled" => Some(false),
            _ => None,
        },
        _ => None,
    }
}
fn valid_id(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn directory(home: &Path, subsystem: &str, create: bool) -> io::Result<PathBuf> {
    if !home.is_absolute() || !valid_subsystem(subsystem) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut path = home.canonicalize()?;
    for component in ["pending", subsystem] {
        path.push(component);
        if create {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            if let Err(e) = builder.create(&path) {
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
        let st = path.symlink_metadata()?;
        if !st.is_dir() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if st.mode() & 0o022 != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
    }
    Ok(path)
}
fn pending_path(home: &Path, subsystem: &str, id: &str) -> io::Result<PathBuf> {
    if !valid_id(id) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(directory(home, subsystem, false)?.join(format!("{id}.json")))
}
pub fn stage_write(
    home: &Path,
    subsystem: &str,
    payload: &Value,
    summary: &str,
    origin: &str,
) -> io::Result<Value> {
    if !payload.is_object()
        || payload["action"]
            .as_str()
            .is_none_or(|a| a.trim().is_empty())
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let dir = directory(home, subsystem, true)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    let random = rusqlite::Connection::open_in_memory().map_err(io::Error::other)?;
    for _ in 0..16 {
        let id: String = random
            .query_row("SELECT lower(hex(randomblob(4)))", [], |r| r.get(0))
            .map_err(io::Error::other)?;
        let record = json!({"id":id,"subsystem":subsystem,"action":payload["action"],"summary":summary.trim(),
            "origin":if origin.is_empty(){"foreground"}else{origin},"created_at":now,"payload":payload});
        let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
        if bytes.len() as u64 > MAX_RECORD {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let tmp = dir.join(format!(".{id}.tmp"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(&tmp) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            v => v?,
        };
        let written = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        let result =
            written.and_then(|_| publish_file_exclusive(&tmp, &dir.join(format!("{id}.json"))));
        let _ = fs::remove_file(&tmp);
        if result? {
            #[cfg(unix)]
            fs::File::open(&dir)?.sync_all()?;
            return Ok(record);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}
pub fn get_pending(home: &Path, subsystem: &str, id: &str) -> Option<Value> {
    let path = pending_path(home, subsystem, id).ok()?;
    let st = path.symlink_metadata().ok()?;
    if !st.is_file() || st.len() > MAX_RECORD {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    (v["id"] == id
        && v["subsystem"] == subsystem
        && v["payload"].is_object()
        && v["action"].is_string()
        && v["action"] == v["payload"]["action"]
        && v["created_at"].is_number())
    .then_some(v)
}
pub fn list_pending(home: &Path, subsystem: &str) -> io::Result<Vec<Value>> {
    let dir = match directory(home, subsystem, false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        other => other?,
    };
    let mut rows = Vec::new();
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        if p.extension().is_some_and(|s| s == "json") {
            if let Some(v) = p
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|id| get_pending(home, subsystem, id))
            {
                rows.push(v);
            }
        }
    }
    rows.sort_by(|a, b| {
        a["created_at"]
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&b["created_at"].as_f64().unwrap_or_default())
    });
    Ok(rows)
}
pub fn pending_count(home: &Path, subsystem: &str) -> io::Result<usize> {
    Ok(list_pending(home, subsystem)?.len())
}
pub fn discard_pending(home: &Path, subsystem: &str, id: &str) -> io::Result<bool> {
    if get_pending(home, subsystem, id).is_none() {
        return Ok(false);
    }
    fs::remove_file(pending_path(home, subsystem, id)?)?;
    Ok(true)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    Blocked(String),
    Stage(String),
}
pub type InlinePrompt<'a> = Option<&'a mut dyn FnMut(&str, &str) -> Choice>;
/// This check adds a write-specific condition after the tool policy gate.
pub fn evaluate_gate(
    ctx: &ApprovalContext,
    config: &Value,
    subsystem: &str,
    summary: &str,
    detail: &str,
    prompt: InlinePrompt<'_>,
) -> GateDecision {
    if ctx.session_key.trim().is_empty() || !valid_subsystem(subsystem) {
        return GateDecision::Blocked("Invalid approval scope".into());
    }
    if write_approval_enabled(config, subsystem) == Some(false) {
        return GateDecision::Allow;
    }
    if let Some(reason) = preapproved::refuse(&ctx.session_key, "write", subsystem) {
        return GateDecision::Blocked(reason);
    }
    let stage = || {
        GateDecision::Stage(format!(
            "Awaiting approval. Review with /{subsystem} pending in an interactive session."
        ))
    };
    if subsystem == SKILLS
        || ctx.origin == "background_review"
        || ctx.no_user_can_answer()
        || write_approval_enabled(config, subsystem).is_none()
    {
        return stage();
    }
    let Some(prompt) = prompt else { return stage() };
    match prompt(summary, detail) {
        Choice::Once | Choice::Session => GateDecision::Allow,
        Choice::Deny => GateDecision::Blocked("User declined the memory write.".into()),
        Choice::Always => stage(),
    }
}
fn field<'a>(op: &'a Value, key: &str) -> &'a str {
    op[key].as_str().unwrap_or("")
}
pub fn skill_gist(op: &Value) -> String {
    let (name, action, content, path) = (
        field(op, "name"),
        field(op, "action"),
        field(op, "content"),
        field(op, "file_path"),
    );
    if !content.is_empty() && matches!(action, "create" | "edit" | "patch") {
        let desc = content
            .lines()
            .find_map(|s| s.strip_prefix("description:"))
            .unwrap_or("")
            .trim()
            .trim_matches(['\'', '"'])
            .chars()
            .take(140)
            .collect::<String>();
        let n = content.chars().count();
        let size = if n >= 1024 {
            format!("{} KB", n / 1024 + 1)
        } else {
            format!("{n} chars")
        };
        return format!(
            "{} '{name}'{} ({size})",
            if action == "create" {
                "create"
            } else {
                "rewrite"
            },
            if desc.is_empty() {
                String::new()
            } else {
                format!(" — {desc}")
            }
        );
    }
    match action {
        "write_file" => format!("write {path} in '{name}'"),
        "remove_file" => format!("remove {path} from '{name}'"),
        "delete" => format!("delete skill '{name}'"),
        "patch" => {
            let count = |s: &str| {
                if s.is_empty() {
                    0
                } else {
                    s.matches('\n').count() + 1
                }
            };
            format!(
                "patch '{name}' {} (+{}/-{} lines)",
                if path.is_empty() { "SKILL.md" } else { path },
                count(field(op, "new_string")),
                count(field(op, "old_string"))
            )
        }
        _ => format!("{action} '{name}'"),
    }
}
pub fn fold_patch(base: &str, old: &str, new: &str, all: bool) -> Result<String, &'static str> {
    if old.is_empty() || !base.contains(old) {
        return Err("patch target not found");
    }
    let count = if all { base.matches(old).count() } else { 1 };
    if base
        .len()
        .saturating_add(count.saturating_mul(new.len().saturating_sub(old.len())))
        > MAX_RECORD as usize
    {
        return Err("patch exceeds preview limit");
    }
    if all {
        return Ok(base.replace(old, new));
    }
    if base.matches(old).nth(1).is_some() {
        return Err("ambiguous patch target");
    }
    Ok(base.replacen(old, new, 1))
}
fn safe_path(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(['\\', ':'])
        && !s.chars().any(char::is_control)
        && s.split('/').all(|p| !matches!(p, "" | ".." | "."))
}
fn diff(label: &str, old: &str, new: &str) -> String {
    if old == new {
        return "(no textual change)".into();
    }
    let mut text = format!(
        "--- a/{label}\n+++ b/{label}\n@@ -1,{} +1,{} @@\n",
        old.lines().count(),
        new.lines().count()
    );
    for (prefix, s) in [('-', old), ('+', new)] {
        for line in s.split_inclusive('\n') {
            text.push(prefix);
            text.push_str(line);
            if !line.ends_with('\n') {
                text.push_str("\n\\ No newline at end of file\n")
            }
        }
    }
    text
}
/// The resolver must constrain reads to the authenticated profile's skill root.
pub fn skill_pending_diff(
    record: &Value,
    mut read: impl FnMut(&str, &str) -> Result<Option<String>, String>,
) -> Result<String, String> {
    if record["subsystem"] != SKILLS {
        return Err("not a skill write".into());
    }
    let p = &record["payload"];
    let batch = p["action"] == "batch";
    let ops = if batch {
        p["operations"]
            .as_array()
            .ok_or("invalid batch")?
            .as_slice()
    } else {
        std::slice::from_ref(p)
    };
    let mut staged: HashMap<(String, String), String> = HashMap::new();
    let mut parts = vec![];
    let mut remaining = MAX_RECORD as usize * 2;
    for (i, op) in ops.iter().enumerate() {
        let name = field(op, "name");
        let mut action = field(op, "action");
        if action == "patch" && !field(op, "content").is_empty() {
            action = "edit";
        }
        let file = field(op, "file_path");
        let label = if matches!(action, "create" | "edit") || file.is_empty() {
            "SKILL.md"
        } else {
            file
        };
        if !safe_path(name) || !safe_path(label) {
            return Err("invalid skill target".into());
        }
        let key = (name.to_owned(), label.to_owned());
        let preview = if action == "delete" {
            staged.retain(|(owner, _), _| owner != name);
            format!("delete skill '{name}'")
        } else {
            let base = match staged.get(&key) {
                Some(s) => s.clone(),
                None => read(name, label)?.unwrap_or_default(),
            };
            let next = match action {
                "create" | "edit" => op["content"]
                    .as_str()
                    .ok_or("missing skill content")?
                    .into(),
                "write_file" => op["file_content"]
                    .as_str()
                    .ok_or("missing file content")?
                    .into(),
                "patch" => fold_patch(
                    &base,
                    field(op, "old_string"),
                    op["new_string"].as_str().ok_or("missing replacement")?,
                    op["replace_all"] == true,
                )?,
                "remove_file" => String::new(),
                _ => return Err("unsupported skill action".into()),
            };
            let shown = if action == "create" {
                next.clone()
            } else {
                diff(label, &base, &next)
            };
            staged.insert(key, next);
            shown
        };
        remaining = remaining
            .checked_sub(preview.len())
            .ok_or("batch preview exceeds limit")?;
        parts.push(if batch {
            format!(
                "## op {}/{}: {}\n\n{preview}",
                i + 1,
                ops.len(),
                skill_gist(op)
            )
        } else {
            preview
        });
    }
    if parts.is_empty() {
        return Err("empty operation batch".into());
    }
    Ok(parts.join("\n\n"))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_PLATFORM", InputType::Text, None)]
};

pub fn lookup_gist_templates(key: &str) -> Option<&'static str> {
    match key {
        "write_file" => Some("write {file_path} in '{name}'"),
        "remove_file" => Some("remove {file_path} from '{name}'"),
        "delete" => Some("delete skill '{name}'"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        id,
    }
    Record {
        payload => {},
    }
}

crate::native::inputs::required! {
    Found {
        path,
    }
    Owner {
        path,
    }
    Payload {
        content,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Op {
        action => "",
        content || "",
        file_content || "",
        name || "",
        old_string || "",
        replace_all,
    }
    Payload {
        name => "",
        new_string || "",
        old_string || "",
        operations || [],
        replace_all,
    }
}

crate::native::inputs::checks! {
    Payload {
        action_is_patch ["action"] eq => "patch",
    }
}
