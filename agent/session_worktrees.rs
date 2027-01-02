//! Observe local checkout use without executing commands or modifying Git metadata.
use crate::persistence::{
    conversation::sessions::SessionRepository, core::identity::SessionId,
    workers::vocabulary::WORKTREES_MODEL_CONFIG_KEY,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};
pub const MAX_ENTRIES: usize = 200;
static LOCK: Mutex<()> = Mutex::new(());
pub fn git_toplevel(path: &Path) -> Option<PathBuf> {
    let start = path
        .canonicalize()
        .or_else(|_| path.parent().unwrap_or(path).canonicalize())
        .ok()?;
    start
        .ancestors()
        .find(|p| p.join(".git").exists())
        .map(Path::to_owned)
}
fn metadata_text(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let mut s = String::new();
    fs::File::open(path)
        .ok()?
        .take(8193)
        .read_to_string(&mut s)
        .ok()?;
    (s.len() <= 8192).then(|| s.trim_start_matches('\u{feff}').trim().into())
}
fn git_dir(root: &Path) -> Option<PathBuf> {
    let marker = root.join(".git");
    if marker.is_dir() {
        return marker.canonicalize().ok();
    }
    let text = metadata_text(&marker)?;
    let raw = text.strip_prefix("gitdir:")?.trim();
    if raw.is_empty() {
        return None;
    }
    root.join(raw).canonicalize().ok()
}
pub fn head_branch(root: &Path) -> Option<String> {
    let text = metadata_text(&git_dir(root)?.join("HEAD"))?;
    text.strip_prefix("ref: refs/heads/").map(str::to_owned)
}
pub fn main_checkout(root: &Path, folders: &[PathBuf]) -> PathBuf {
    let Some(dir) = git_dir(root) else {
        return root.into();
    };
    let Some(common) =
        metadata_text(&dir.join("commondir")).and_then(|p| dir.join(p).canonicalize().ok())
    else {
        return root.into();
    };
    for folder in folders {
        if let Some(top) = git_toplevel(folder) {
            if top.join(".git").is_file() && git_dir(&top).as_ref() == Some(&common) {
                return top;
            }
        }
    }
    if common.file_name().is_some_and(|n| n == ".git") {
        return common.parent().unwrap_or(root).to_owned();
    }
    root.into()
}
pub fn git_c_operands(command: &str) -> Vec<String> {
    let mut tokens = vec![];
    let mut word = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut comment = false;
    for c in command.chars() {
        if comment {
            if c != '\n' {
                continue;
            }
            comment = false
        }
        if escaped {
            word.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None
            } else {
                word.push(c)
            }
        } else if matches!(c, '\'' | '"') {
            quote = Some(c)
        } else if c == '#' && word.is_empty() {
            comment = true
        } else if c.is_whitespace() || ";&|()".contains(c) {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word))
            }
            if ";&|()\n".contains(c) {
                tokens.push(c.to_string())
            }
        } else {
            word.push(c)
        }
    }
    if quote.is_some() || escaped {
        return vec![];
    }
    if !word.is_empty() {
        tokens.push(word)
    }
    let mut out = vec![];
    let mut it = tokens.into_iter().peekable();
    while let Some(cmd) = it.next() {
        if cmd != "git" {
            continue;
        }
        while it.peek().is_some_and(|s| s.starts_with('-')) {
            let Some(opt) = it.next() else { break };
            match opt.as_str() {
                "-C" => out.extend(it.next()),
                "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env"
                | "--super-prefix" | "--exec-path" | "--list-cmds" => {
                    it.next();
                }
                _ => {}
            }
        }
    }
    out
}
fn resolve(raw: &str, base: Option<&Path>) -> Option<PathBuf> {
    let p = raw.trim();
    if p.is_empty() {
        return None;
    }
    if p == "~" || p.starts_with("~/") {
        return Some(
            PathBuf::from(std::env::var_os("HOME")?).join(p.strip_prefix("~/").unwrap_or("")),
        );
    }
    if Path::new(p).is_absolute() {
        Some(p.into())
    } else {
        Some(base?.join(p))
    }
}
pub fn terminal_dirs(args: &Value, cwd: Option<&Path>, result: &str) -> Vec<PathBuf> {
    let base = args["workdir"]
        .as_str()
        .and_then(|p| resolve(p, cwd))
        .or_else(|| cwd.map(Path::to_owned));
    let end = serde_json::from_str::<Value>(result)
        .ok()
        .and_then(|r| resolve(r["cwd"].as_str()?, None));
    let mut paths: Vec<_> = base.iter().cloned().collect();
    for raw in git_c_operands(args["command"].as_str().unwrap_or_default()) {
        if let Some(dir) = end
            .iter()
            .chain(base.iter())
            .filter_map(|b| resolve(&raw, Some(b)))
            .find(|p| p.is_dir())
        {
            paths.push(dir)
        }
    }
    paths.extend(end);
    paths
}
pub fn stored_entries(value: &Value) -> Vec<Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["path"].as_str().is_some_and(|p| !p.is_empty()))
        .cloned()
        .collect()
}
pub fn merge(mut entries: Vec<Value>, rows: Vec<Value>) -> Vec<Value> {
    for row in rows {
        let same = |known: &Value| known["subagent_id"] == row["subagent_id"];
        if let Some(index) = entries
            .iter()
            .position(|r| same(r) && r["path"] == row["path"])
        {
            if !row["subagent_id"].is_null() && entries.iter().rposition(same) != Some(index) {
                let old = entries.remove(index);
                entries.push(old);
            }
        } else if entries.len() < MAX_ENTRIES {
            entries.push(row)
        }
    }
    entries
}
pub struct WorktreeCall<'a> {
    pub local: bool,
    pub tool: &'a str,
    pub args: &'a Value,
    pub cwd: Option<&'a Path>,
    pub result: &'a str,
    pub landed_files: &'a [String],
    pub subagent: Option<&'a str>,
    pub goal: Option<&'a str>,
}
pub fn note_tool_call<R: SessionRepository>(
    store: &R,
    root: &SessionId,
    call: WorktreeCall<'_>,
) -> Result<(), R::Error> {
    if !call.local {
        return Ok(());
    }
    let dirs = match call.tool {
        "terminal" => terminal_dirs(call.args, call.cwd, call.result),
        "patch" | "write_file" => call
            .landed_files
            .iter()
            .filter_map(|f| resolve(f, call.cwd)?.parent().map(Path::to_owned))
            .collect(),
        _ => return Ok(()),
    };
    let mut seen = HashSet::new();
    let goal = call
        .goal
        .map(|g| g.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(160).collect::<String>());
    let mut rows: Vec<_> = dirs
        .iter()
        .rev()
        .filter_map(|p| git_toplevel(p))
        .filter(|p| seen.insert(p.clone()))
        .filter_map(|p| Some(json!({"path":p.to_str()?,"subagent_id":call.subagent,"goal":goal})))
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    rows.reverse();
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let raw = store.get_model_config_value(
        root.clone(),
        WORKTREES_MODEL_CONFIG_KEY.into(),
        Value::Null,
    )?;
    let next = Value::Array(merge(stored_entries(&raw), rows));
    if next != raw {
        store.patch_model_config_at_tip(
            root.clone(),
            [(WORKTREES_MODEL_CONFIG_KEY.into(), Some(next))]
                .into_iter()
                .collect(),
        )?;
    }
    Ok(())
}

crate::native::inputs::fields! {
    Args {
        command,
        workdir,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        path,
        subagent_id,
    }
}

pub const GOAL_CHARS: usize = 160;

crate::native::inputs::required! {
    Known {
        path,
    }
    Row {
        path,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Command {
        git ["git"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Known {
        subagent_id,
    }
    Resume {
        goal,
    }
}

/// Read checkout metadata only inside the directories authorized for this
/// session. Linked worktrees have their own HEAD and a separate common dir.
pub fn inspected_checkout(path: &Path, roots: &[PathBuf]) -> Option<(Option<String>, PathBuf)> {
    let allowed = |p: &Path| {
        roots
            .iter()
            .any(|root| root.is_absolute() && p.starts_with(root))
    };
    if !path.is_absolute() || !allowed(path) || path.canonicalize().ok()? != path || !path.is_dir()
    {
        return None;
    }
    let marker = path.join(".git");
    let metadata = fs::symlink_metadata(&marker).ok()?;
    let dir = if metadata.is_dir() {
        marker
    } else if metadata.is_file() {
        let raw = metadata_text(&marker)?;
        let ref_path = raw.strip_prefix("gitdir:")?.trim();
        if ref_path.is_empty() || ref_path.chars().any(char::is_control) {
            return None;
        }
        let resolved = path.join(ref_path).canonicalize().ok()?;
        if !allowed(&resolved) || !resolved.is_dir() {
            return None;
        }
        resolved
    } else {
        return None;
    };
    let file = |path: &Path| {
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return None;
            }
        }
        metadata_text(path)
    };
    let head = file(&dir.join("HEAD"))?;
    let branch = head
        .strip_prefix("ref: refs/heads/")
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .map(str::to_owned);
    let common = dir.join("commondir");
    let repo = match fs::symlink_metadata(&common) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => path.to_owned(),
        Ok(_) => {
            let raw = file(&common)?;
            let resolved = dir.join(raw).canonicalize().ok()?;
            if !allowed(&resolved) || resolved.file_name()? != ".git" || !resolved.is_dir() {
                return None;
            }
            resolved.parent()?.to_owned()
        }
        Err(_) => return None,
    };
    allowed(&repo).then_some((branch, repo))
}
