//! Windows hosts supply GetSystemDirectoryW directly, never from a search path.
use std::path::{Path, PathBuf};
pub fn system_tool(name: &str, system_directory: Option<&Path>) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\', ':', '\0']) || matches!(name, "." | "..") {
        return None;
    }
    if !cfg!(windows) {
        return Some(name.into());
    }
    let dir = system_directory.filter(|p| p.is_absolute())?;
    let name = name.to_ascii_lowercase();
    Some(dir.join(format!(
        "{}.exe",
        name.strip_suffix(".exe").unwrap_or(&name)
    )))
}
