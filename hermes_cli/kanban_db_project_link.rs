//! Recover project identity from canonical tasks without opening the creator's store.
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
fn canonical(path: &str) -> PathBuf {
    let mut resolved = PathBuf::new();
    for item in Path::new(path).components() {
        match item {
            Component::CurDir => continue,
            Component::ParentDir => {
                resolved.pop();
            }
            _ => {
                resolved.push(item);
                if let Ok(p) = resolved.canonicalize() {
                    resolved = p;
                }
            }
        }
    }
    #[cfg(windows)]
    {
        return PathBuf::from(resolved.to_string_lossy().to_lowercase());
    }
    #[cfg(not(windows))]
    resolved
}
pub fn same_dir_workspace(
    kind: Option<&str>,
    path: Option<&str>,
    other_kind: Option<&str>,
    other_path: Option<&str>,
) -> bool {
    let (Some("dir"), Some(a), Some("dir"), Some(b)) = (kind, path, other_kind, other_path) else {
        return false;
    };
    Path::new(a).is_absolute() && Path::new(b).is_absolute() && canonical(a) == canonical(b)
}
fn slug_or_none(value: &str) -> Option<String> {
    let s = value.trim().to_lowercase();
    (s.len() <= 64
        && s.as_bytes().first()?.is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
    .then_some(s)
}
pub fn project_from_source_task(
    task: &Value,
    project_id: &str,
    kind: Option<&str>,
    path: Option<&str>,
) -> Option<(Value, Option<String>)> {
    if task["project_id"].as_str() != Some(project_id) {
        return None;
    }
    let source = task["workspace_path"].as_str()?;
    let (slug, primary, repo) = match task["workspace_kind"].as_str()? {
        "dir" if same_dir_workspace(Some("dir"), Some(source), kind, path) => {
            (slug_or_none(project_id)?, source, None)
        }
        "worktree" => {
            let p = Path::new(source);
            let id = task["id"].as_str()?;
            if !p.is_absolute()
                || p.file_name()?.to_str()? != id
                || p.parent()?.file_name()? != ".worktrees"
            {
                return None;
            }
            let repo = p.parent()?.parent()?.to_str()?;
            let slug = task["branch_name"]
                .as_str()
                .and_then(|s| s.split_once('/'))
                .filter(|(_, leaf)| *leaf == id || leaf.starts_with(&format!("{id}-")))
                .and_then(|(prefix, _)| slug_or_none(prefix))
                .or_else(|| slug_or_none(project_id))?;
            (slug, repo, Some(repo.to_owned()))
        }
        _ => return None,
    };
    Some((
        json!({"id":project_id,"slug":slug,"name":slug,"created_at":0,"primary_path":primary}),
        repo,
    ))
}
pub fn board_project_link<E>(
    read_meta: impl FnOnce(Option<&str>) -> Result<Value, E>,
    board: Option<&str>,
) -> (Option<String>, Option<String>) {
    let Ok(data) = read_meta(board) else {
        return (None, None);
    };
    let read = |key: &str| {
        data[key]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(String::from)
    };
    let id = read("project_id");
    let owner = id.as_ref().and_then(|_| read("project_profile"));
    (id, owner)
}
#[derive(Debug, PartialEq, Eq)]
pub struct MissingProjectOwner {
    pub owner: String,
    pub project_id: String,
}
impl std::fmt::Display for MissingProjectOwner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f,"this board's project {:?} belongs to agent {:?}, which no longer has it; re-point the board's project in its settings",self.project_id,self.owner)
    }
}
impl std::error::Error for MissingProjectOwner {}
pub fn lookup_project<P, E>(
    project_id: &str,
    owner: Option<&str>,
    profile: impl FnOnce(&str, &str) -> Option<P>,
    local: impl FnOnce(&str) -> Result<Option<P>, E>,
) -> Result<Option<P>, MissingProjectOwner> {
    if let Some(owner) = owner.filter(|s| !s.is_empty()) {
        return profile(owner, project_id)
            .map(Some)
            .ok_or_else(|| MissingProjectOwner {
                owner: owner.into(),
                project_id: project_id.into(),
            });
    }
    Ok(local(project_id).ok().flatten())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owner_never_falls_back() {
        assert!(
            lookup_project::<Value, ()>("p", Some("other"), |_, _| None, |_| panic!()).is_err()
        );
    }
    #[test]
    #[cfg(unix)]
    fn source_scope() {
        let mut task = json!({"id":"t1","project_id":"p","workspace_kind":"worktree","workspace_path":"/repo/.worktrees/t1","branch_name":"Foo/t1-build"});
        let (p, r) = project_from_source_task(&task, "p", None, None).unwrap();
        assert_eq!(p["slug"], "foo");
        assert_eq!(r.as_deref(), Some("/repo"));
        task["workspace_kind"] = json!("dir");
        assert!(project_from_source_task(&task, "p", Some("dir"), Some("/other")).is_none());
        assert!(same_dir_workspace(
            Some("dir"),
            Some("/repo/./a/.."),
            Some("dir"),
            Some("/repo")
        ));
    }
}
