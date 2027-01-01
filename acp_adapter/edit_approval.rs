//! Edit review is an additional constraint on the session gate. No edits run here.
use super::permissions::{await_permission, build_permission_options, next_id, LocalPermissionUi};
use crate::approval::{
    context::{ApprovalContext, ScopedGate},
    gate::Choice,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::Duration,
};

pub struct EditProposal {
    paths: Vec<PathBuf>,
    old_text: Option<String>,
    new_text: String,
    local: bool,
}
fn sensitive(path: &Path) -> bool {
    path.components().any(|part| {
        let Some(name) = part.as_os_str().to_str() else {
            return true;
        };
        let lower = name.to_ascii_lowercase();
        lower.starts_with(".env")
            || matches!(
                lower.as_str(),
                ".git" | ".ssh" | "id_rsa" | "id_ed25519" | ".amateras"
            )
    })
}
fn resolved(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !m.file_type().is_symlink() => path.canonicalize().ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))
        }
        _ => None,
    }
}
pub fn should_auto_approve_edit(edit: &EditProposal, policy: &str, cwd: &Path) -> bool {
    if !edit.local || edit.paths.is_empty() {
        return false;
    }
    let root = cwd.canonicalize().ok().filter(|p| p.is_dir());
    let tmp = std::env::temp_dir().canonicalize().ok();
    edit.paths.iter().all(|p| {
        let Some(real) = resolved(p) else {
            return false;
        };
        if sensitive(p) || sensitive(&real) {
            return false;
        }
        match policy {
            "session" => true,
            "workspace_session" => root
                .iter()
                .chain(tmp.iter())
                .any(|base| real.starts_with(base)),
            _ => false,
        }
    })
}
fn patch_paths(body: &str) -> Result<Vec<&str>, &'static str> {
    let mut paths = Vec::new();
    for line in body.lines() {
        let Some(header) = line.trim_start().strip_prefix("***") else {
            continue;
        };
        let header = header.trim();
        if matches!(header, "Begin Patch" | "End Patch" | "End of File") {
            continue;
        }
        if let Some(m) = header.strip_prefix("Move File:") {
            let (a, b) = m.split_once("->").ok_or("invalid move")?;
            paths.extend([a.trim(), b.trim()]);
        } else {
            let path = ["Add File:", "Update File:", "Delete File:"]
                .iter()
                .find_map(|k| header.strip_prefix(*k))
                .ok_or("unsupported patch header")?;
            paths.push(path.trim());
        }
    }
    if paths.is_empty() {
        return Err("missing patch paths");
    }
    Ok(paths)
}
/// The host reads only paths approved by its storage policy and supplies a display-safe preview.
pub fn build_edit_proposal(
    tool: &str,
    args: &Value,
    cwd: &Path,
    local: bool,
    read: impl FnOnce(&Path) -> Result<Option<String>, &'static str>,
) -> Result<EditProposal, &'static str> {
    let patch = tool == "patch" && args.get("patch").is_some();
    let strings = if patch {
        if ["path", "old_string", "new_string", "replace_all"]
            .iter()
            .any(|k| args.get(*k).is_some())
        {
            return Err("ambiguous patch");
        }
        patch_paths(args["patch"].as_str().ok_or("missing patch")?)?
    } else {
        vec![args["path"].as_str().ok_or("missing edit path")?]
    };
    let mut paths = vec![];
    for raw in strings {
        if raw.trim().is_empty() || raw.starts_with('~') || raw.chars().any(char::is_control) {
            return Err("invalid path");
        }
        paths.push(cwd.join(raw));
    }
    let mut old = if local
        && paths.len() == 1
        && !sensitive(&paths[0])
        && resolved(&paths[0]).is_some_and(|p| !sensitive(&p))
    {
        read(&paths[0])?
    } else {
        None
    };
    let new_text = match tool {
        "write_file" => args["content"]
            .as_str()
            .ok_or("missing content")?
            .to_owned(),
        "patch" if patch => args["patch"].as_str().ok_or("missing patch")?.to_owned(),
        "patch" => {
            let from = args["old_string"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or("missing match")?;
            let to = args["new_string"].as_str().ok_or("missing replacement")?;
            if let Some(text) = &old {
                let count = text.matches(from).count();
                let all = match args.get("replace_all") {
                    Some(Value::Bool(v)) => *v,
                    None => false,
                    _ => return Err("invalid replacement mode"),
                };
                if count == 0 || (count > 1 && !all) {
                    return Err("missing or ambiguous match");
                }
                text.replace(from, to)
            } else if !local || sensitive(&paths[0]) {
                old = Some(from.to_string());
                to.to_string()
            } else {
                return Err("file unavailable");
            }
        }
        _ => return Err("not an edit"),
    };
    Ok(EditProposal {
        paths,
        old_text: old,
        new_text,
        local,
    })
}
pub fn build_acp_edit_tool_call(edit: &EditProposal, redact: impl Fn(&str) -> String) -> Value {
    let path = edit
        .paths
        .iter()
        .map(|p| redact(&p.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(", ");
    json!({"toolCallId":next_id("edit-approval"),"title":format!("Approve edit: {path}"),
        "kind":"edit","status":"pending","content":[{"type":"diff","path":path,
        "oldText":edit.old_text.as_deref().map(&redact),"newText":redact(&edit.new_text)}]})
}
pub struct EditReview<'a> {
    pub gate: &'a mut ScopedGate,
    pub ctx: &'a ApprovalContext,
    pub cwd: &'a Path,
    pub local: bool,
    pub policy: &'a str,
    pub timeout: Duration,
    pub ui: &'a mut dyn LocalPermissionUi,
}
impl EditReview<'_> {
    pub fn maybe_require_edit_approval(
        &mut self,
        tool: &str,
        args: &Value,
        read: impl FnOnce(&Path) -> Result<Option<String>, &'static str>,
        redact: impl Fn(&str) -> String,
    ) -> Result<(), &'static str> {
        if !matches!(tool, "write_file" | "patch") {
            return Err("unsupported edit tool");
        }
        self.gate.authorize(self.ctx, tool, args)?;
        let edit = build_edit_proposal(tool, args, self.cwd, self.local, read)?;
        if should_auto_approve_edit(&edit, self.policy, self.cwd) {
            return Ok(());
        }
        let call = build_acp_edit_tool_call(&edit, redact);
        let options = build_permission_options(false, false, false);
        if await_permission(
            self.ui,
            &self.ctx.session_key,
            &call,
            &options,
            self.timeout,
        )
        .0 == Choice::Once
        {
            Ok(())
        } else {
            Err("edit approval denied")
        }
    }
}

pub fn matches_sensitive_auto_approve_names(value: &str) -> bool {
    matches!(
        value,
        ".env" | ".env.local" | ".env.production" | "id_rsa" | "id_ed25519"
    )
}

crate::native::inputs::required! {
    Args {
        patch,
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Args {
        path,
    }
    Arguments {
        content,
        new_string,
        old_string,
        patch,
        path || "",
        replace_all => false,
    }
}
