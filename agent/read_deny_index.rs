//! Read-side preflight. The file opener must also enforce its own descriptor checks.
use super::file_safety::{is_credential_name, pseudo_filesystem, resolve_below};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
#[derive(Default)]
pub struct Index {
    stores: BTreeSet<PathBuf>,
    files: BTreeSet<PathBuf>,
}
impl Index {
    pub fn add_home(&mut self, home: &Path) -> std::io::Result<()> {
        let base = home.canonicalize()?;
        for name in [
            ".ssh",
            ".aws",
            ".gnupg",
            ".kube",
            ".docker",
            ".azure",
            ".codex",
            ".config/gh",
            ".config/gcloud",
        ] {
            self.add_store(&base.join(name))
        }
        Ok(())
    }
    pub fn add_store(&mut self, path: &Path) {
        self.stores.insert(path.to_owned());
        if let Ok(real) = path.canonicalize() {
            self.stores.insert(real);
        }
    }
    pub fn add_file(&mut self, path: &Path) {
        self.files.insert(path.to_owned());
        if let Ok(real) = path.canonicalize() {
            self.files.insert(real);
        }
    }
    pub fn blocked(&self, path: &Path) -> bool {
        pseudo_filesystem(path)
            || self.files.contains(path)
            || self.stores.iter().any(|base| path.starts_with(base))
            || path
                .file_name()
                .and_then(|s| s.to_str())
                .is_none_or(is_credential_name)
    }
    pub fn checked(&self, base: &Path, relative: &Path) -> Result<PathBuf, &'static str> {
        if self.blocked(&base.join(relative)) {
            return Err("protected path");
        }
        let target = resolve_below(base, relative).ok_or("outside workspace or unavailable")?;
        if self.blocked(&target) || !target.is_file() {
            return Err("protected path");
        }
        Ok(target)
    }
}

crate::native::records::record! {
    pub struct ReadDenyIndex {
        hub_dirs: Vec<String>,
        credential_files: std::collections::BTreeSet<String>,
        denied_dirs: Vec<(String, String, String)>,
        under: Vec<String>,
    }
}
