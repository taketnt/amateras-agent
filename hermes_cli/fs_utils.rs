use std::{io, path::Path};

/// Retry read-only tree removal without traversing directory links.
pub fn rmtree_force(path: &Path) -> io::Result<()> {
    crate::utils::files::rmtree_readonly(path, false)
}
