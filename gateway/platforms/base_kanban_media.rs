use std::path::{Path, PathBuf};

pub const KANBAN_HOME: &str = "AMATERAS_KANBAN_HOME";
pub const KANBAN_ATTACHMENTS_ROOT: &str = "AMATERAS_KANBAN_ATTACHMENTS_ROOT";
fn expand(path: &str, user_home: &Path) -> PathBuf {
    let p = Path::new(path.trim());
    p.strip_prefix("~")
        .map(|rest| user_home.join(rest))
        .unwrap_or_else(|_| p.to_owned())
}
pub fn kanban_root(root: &Path, home: &Path, configured: Option<&str>) -> PathBuf {
    configured
        .filter(|s| !s.trim().is_empty())
        .map(|s| expand(s, home))
        .unwrap_or_else(|| root.to_owned())
}
pub fn board_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(root.join("kanban/boards"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}
fn valid_slug(p: &Path) -> bool {
    let Some(s) = p.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    (1..=64).contains(&s.len())
        && s.bytes().enumerate().all(|(i, c)| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || (i > 0 && matches!(c, b'_' | b'-'))
        })
}
pub fn attachment_roots(root: &Path, user_home: &Path, configured: Option<&str>) -> Vec<PathBuf> {
    if let Some(path) = configured.filter(|s| !s.trim().is_empty()) {
        return vec![expand(path, user_home)];
    }
    let mut roots = vec![root.join("kanban/attachments")];
    roots.extend(
        board_dirs(root)
            .into_iter()
            .filter(|p| !p.is_symlink() && valid_slug(p) && p.join("kanban.db").is_file())
            .map(|p| p.join("attachments")),
    );
    roots
}
pub fn board_db_paths(root: &Path) -> Vec<PathBuf> {
    board_dirs(root)
        .into_iter()
        .flat_map(|dir| super::base::sqlite_files("kanban.db").map(move |name| dir.join(name)))
        .collect()
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_ATTACHMENTS_ROOT", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_HOME", InputType::Text, None),
    ]
};
