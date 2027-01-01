use std::path::{Path, PathBuf};
pub fn workspace_path(home: &Path, segments: &[&str]) -> Result<PathBuf, u16> {
    if segments.iter().any(|part| {
        part.is_empty() || matches!(*part, "." | "..") || part.contains(['/', '\\', '\0'])
    }) {
        return Err(403);
    }
    let root = home.join("workspace");
    if root.is_symlink() {
        return Err(403);
    }
    crate::hermes_cli::web_server_files::existing_under(
        &root,
        &segments.iter().collect::<PathBuf>(),
    )
}

crate::native::inputs::fields! {
    @module option_inputs;
    Form {
        file,
    }
}
