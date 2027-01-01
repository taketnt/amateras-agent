use super::errors::{GatewayResult, ToolGatewayError as Error};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

fn refused() -> Error {
    Error::refuse(
        "FILE_NOT_ALLOWED",
        "Invalid relative file path or conflicting file names.",
    )
}
fn invalid_segment(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.len() == 4
            && matches!(stem.as_bytes()[3], b'1'..=b'9');
    part.is_empty()
        || part.len() > 255
        || part.ends_with(['.', ' '])
        || reserved
        || part
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*\\".contains(c))
}
/// The host supplies Unicode NFC validation. Without it, accept only ASCII.
pub fn check_tree_paths(paths: &[String]) -> GatewayResult<()> {
    check_tree_paths_with(paths, str::is_ascii)
}
pub fn check_tree_paths_with(paths: &[String], is_nfc: impl Fn(&str) -> bool) -> GatewayResult<()> {
    let mut seen = BTreeMap::new();
    for path in paths {
        if path.len() > 1024 || !is_nfc(path) {
            return Err(refused());
        }
        let mut prefix = String::new();
        let mut parts = path.split('/').peekable();
        let mut depth = 0;
        while let Some(part) = parts.next() {
            depth += 1;
            if depth > 32 || invalid_segment(part) {
                return Err(refused());
            }
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let file = parts.peek().is_none();
            let key = prefix.to_uppercase().to_lowercase();
            if let Some((old, was_file)) = seen.insert(key, (prefix.clone(), file)) {
                if file || was_file || old != prefix {
                    return Err(refused());
                }
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Location {
    pub visible: String,
    pub host: PathBuf,
    pub workspace: Option<PathBuf>,
}
pub struct Mount {
    pub host: PathBuf,
    pub guest: PathBuf,
    pub read_only: bool,
}
pub trait PathPolicy {
    fn resolve(&self, path: &Path) -> Option<PathBuf>;
    fn permitted(&self, path: &Path, writing: bool) -> bool;
    fn home(&self) -> &Path;
    fn target_state(&self, path: &Path) -> TargetState;
}
#[derive(PartialEq, Eq)]
pub enum TargetState {
    Missing,
    Empty,
    Directory,
    Blocked,
}
pub fn location(
    policy: &impl PathPolicy,
    visible: &Path,
    backend: &str,
    hosted: bool,
    mounts: &[Mount],
    writing: bool,
) -> GatewayResult<Location> {
    let raw = visible.to_str().ok_or_else(refused)?;
    if hosted
        || !visible.is_absolute()
        || raw.starts_with("//")
        || raw.starts_with("\\\\")
        || raw.contains('\0')
        || visible.components().any(|c| c == Component::ParentDir)
    {
        return Err(refused());
    }
    let (path, workspace) = match backend {
        "local" => (visible.to_owned(), None),
        "docker" => {
            let m = mounts
                .iter()
                .filter(|m| visible.starts_with(&m.guest))
                .max_by_key(|m| m.guest.components().count())
                .ok_or_else(refused)?;
            if !m.guest.is_absolute()
                || !m.host.is_absolute()
                || mounts.iter().filter(|a| a.guest == m.guest).count() != 1
                || writing && m.read_only
            {
                return Err(refused());
            }
            let path = m
                .host
                .join(visible.strip_prefix(&m.guest).map_err(|_| refused())?);
            if !policy
                .resolve(&path)
                .ok_or_else(refused)?
                .starts_with(policy.resolve(&m.host).ok_or_else(refused)?)
            {
                return Err(refused());
            }
            (
                path,
                (m.guest == Path::new("/workspace")).then(|| m.host.clone()),
            )
        }
        _ => return Err(refused()),
    };
    let resolved = policy.resolve(&path).ok_or_else(refused)?;
    if !resolved.is_absolute()
        || writing && resolved != path
        || !policy.permitted(&resolved, writing)
    {
        return Err(refused());
    }
    Ok(Location {
        visible: raw.into(),
        host: resolved,
        workspace,
    })
}
pub fn require_target(
    policy: &impl PathPolicy,
    folder: &Location,
    directory: bool,
) -> GatewayResult<()> {
    let p = &folder.host;
    let home = policy.home();
    let sandbox = folder.workspace.as_ref().is_some_and(|w| {
        w.ends_with("workspace")
            && p.starts_with(w)
            && w.parent().and_then(Path::parent) == Some(home.join("sandboxes/docker").as_path())
    });
    if !p.is_absolute()
        || p.parent().is_none()
        || !home.is_absolute()
        || p.starts_with(home) && !sandbox && !p.starts_with(home.join("workspace"))
        || policy.resolve(p).as_ref() != Some(p)
        || !policy.permitted(p, true)
    {
        return Err(Error::refuse(
            "PULL_TARGET_NOT_ALLOWED",
            "Choose a permitted workspace directory.",
        ));
    }
    match policy.target_state(p) {
        TargetState::Missing | TargetState::Empty => Ok(()),
        TargetState::Directory if !directory => Ok(()),
        _ => Err(Error::refuse(
            "PULL_TARGET_NOT_EMPTY",
            "Choose an empty or missing directory.",
        )),
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Location {
        visible,
        host,
        workspace => null,
    }
}

crate::native::patterns::compiled!(
    RESERVED_PATTERN,
    r#"(?i)\A(?:(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\..*)?)\z"#
);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conflicts() {
        for p in ["a/../b", "a/CON.txt", "lpt9", "a/b.", "a//b", "x\\y"] {
            assert!(check_tree_paths(&[p.into()]).is_err());
        }
        assert!(check_tree_paths(&["a/b".into(), "A/c".into()]).is_err());
        assert!(check_tree_paths(&["a/b".into(), "a/c".into()]).is_ok());
        assert!(check_tree_paths(&["a/b".into(), "a".into()]).is_err());
    }
}
